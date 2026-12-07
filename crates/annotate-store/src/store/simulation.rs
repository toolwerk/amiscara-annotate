//! Simulated sync (#34): two to four devices, each with the real store on its own copy of
//! the library, connected by a sync service in memory ([`SyncWorld`]) that delivers late,
//! in any order and in pieces, evicts files, brings back older versions and makes conflict
//! copies, but never throws bytes away.
//!
//! A run is a random list of actions: changes to annotations (note text, colour, tags,
//! anchors, trash, restore, delete for good), transfers, devices going offline and online,
//! reading the logs, restarts of the app and time going on (minutes, a day, a week; clocks
//! of the devices up to five minutes apart). The library is created by the first device
//! alone, or by every device at once before the sync service has brought any file (#157).
//! At the end every device syncs, and then:
//!
//! - every copy of the library equals the cloud;
//! - every device reads the id of the `library.json` the cloud kept; conflict copies of it
//!   exist only if the devices created the library at once, with at most one version per
//!   device that lost;
//! - every device has the same local state, and it equals a state built from every line a
//!   store confirmed;
//! - every confirmed line stands word for word in a log of the cloud, and no two of them
//!   share a time (device and HLC);
//! - no conflict copy of a log is left in the folders of the ids of a device, as its
//!   `device.json` names them across restarts: each one was taken over and deleted (#186,
//!   #254);
//! - only broken pieces are in quarantine (`rest`, `damaged`).
//!
//! 256 runs in each of the two normal tests, one per way of creating the library
//! (`PROPTEST_CASES` sets more), 10 000 in the long one, which
//! `scripts/sync-sim.sh` runs in a release build (`docs/store.md`, "Tests").

use std::collections::BTreeSet;
use std::sync::Arc;

use proptest::collection::vec;
use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;
use serde_json::json;

use super::*;
use crate::files::{DATA_FOLDER, LOG_FOLDER};
use crate::library::{LIBRARY_FILE, read_library_id};
use crate::snapshot::STATE_FOLDER;
use crate::state::QuarantineReason;
use crate::state::tests::{Row, rows};
use crate::store::sync::EntryState;
use crate::testing::lines::{
    SHA, SHA2, anchor_data, annotation, annotation_data, body, change, doc, object,
};
use crate::testing::sync::{DeviceFiles, SyncWorld};
use crate::testing::{FakeFiles, Folder, ManualClock};

/// 2026-11-20T14:07:05Z
const NOV: u64 = 1_795_183_625_000;
const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// The clocks of the devices lie up to this far apart.
const MAX_SKEW: u64 = 5 * MINUTE;
/// Time going on past this is left out, so nothing reaches the 30 days of the trash.
const MAX_TIME: u64 = 20 * DAY;

const COLORS: [&str; 4] = ["#ffd400", "#34c759", "#0a84ff", "#ff3b30"];
const TAGS: [&str; 3] = ["klausur", "frage", "wichtig"];

#[derive(Debug, Clone)]
enum Action {
    /// A change on a device: `kind` 0 to 8 (see [`Sim::write`]), on annotation `object`,
    /// with `value` choosing colour, text, tag or file version.
    Write {
        device: usize,
        kind: u8,
        object: u8,
        value: u8,
    },
    Upload {
        device: usize,
        pick: usize,
    },
    Download {
        device: usize,
        pick: usize,
    },
    Deliver {
        pick: usize,
        piece: usize,
    },
    Revert {
        device: usize,
        pick: usize,
    },
    Evict {
        device: usize,
        pick: usize,
    },
    Online {
        device: usize,
        online: bool,
    },
    Refresh {
        device: usize,
    },
    Restart {
        device: usize,
    },
    Advance {
        ms: u64,
    },
}

fn actions() -> impl Strategy<Value = Vec<Action>> {
    let device = 0..4_usize;
    let pick = 0..64_usize;
    let later = prop_oneof![
        8 => 0..10 * MINUTE,
        1 => 23 * HOUR..26 * HOUR,
        1 => Just(7 * DAY),
    ];
    let action = prop_oneof![
        8 => (device.clone(), 0..9_u8, 1..=4_u8, 0..8_u8).prop_map(
            |(device, kind, object, value)| Action::Write { device, kind, object, value }
        ),
        3 => (device.clone(), pick.clone()).prop_map(|(device, pick)| Action::Upload { device, pick }),
        3 => (device.clone(), pick.clone()).prop_map(|(device, pick)| Action::Download { device, pick }),
        5 => (pick.clone(), 1..300_usize).prop_map(|(pick, piece)| Action::Deliver { pick, piece }),
        3 => (device.clone(), pick.clone()).prop_map(|(device, pick)| Action::Revert { device, pick }),
        1 => (device.clone(), pick).prop_map(|(device, pick)| Action::Evict { device, pick }),
        1 => (device.clone(), any::<bool>()).prop_map(|(device, online)| Action::Online { device, online }),
        3 => device.clone().prop_map(|device| Action::Refresh { device }),
        2 => device.prop_map(|device| Action::Restart { device }),
        2 => later.prop_map(|ms| Action::Advance { ms }),
    ];
    vec(action, 1..60)
}

/// One device: its data and cache folder, its id, its clock and its store, if open.
struct Device {
    folder: Folder,
    files: Arc<DeviceFiles>,
    identity: Arc<DeviceIdentity>,
    clock: Arc<ManualClock>,
    skew: u64,
    store: Option<LibraryStore>,
}

impl Device {
    /// The store, opened if it is not. `None` while a file it needs is evicted.
    fn store(&mut self) -> Option<&LibraryStore> {
        if self.store.is_none() {
            match LibraryStore::open(
                Arc::clone(&self.files) as Arc<dyn LibraryFiles>,
                Arc::clone(&self.identity),
                Arc::clone(&self.clock) as Arc<dyn WallClock>,
                &self.folder.path().join("cache"),
            ) {
                Ok(store) => self.store = Some(store),
                Err(StoreError::NotDownloaded(_)) => return None,
                Err(err) => panic!("open: {err}"),
            }
        }
        self.store.as_ref()
    }
}

struct Sim {
    world: SyncWorld,
    devices: Vec<Device>,
    /// Milliseconds since `NOV`.
    time: u64,
    /// Every line a store confirmed.
    written: Vec<Appended>,
    /// Whether every device created the library at once.
    together: bool,
}

impl Sim {
    /// `count` devices with their clocks `skews` apart. With `together` every device
    /// creates the library before the sync service has brought any file of another
    /// device, so each writes its own `library.json` and the service keeps one.
    fn new(count: usize, skews: &[u64], together: bool) -> Self {
        let world = SyncWorld::new(count);
        let devices = (0..count)
            .map(|n| {
                let folder = Folder::new("sync-sim");
                let identity =
                    Arc::new(DeviceIdentity::open(&folder.path().join("data")).expect("identity"));
                let skew = skews[n];
                Device {
                    folder,
                    files: Arc::new(world.files(n)),
                    identity,
                    clock: Arc::new(ManualClock::new(NOV + skew)),
                    skew,
                    store: None,
                }
            })
            .collect();
        let mut sim = Self {
            world,
            devices,
            time: 0,
            written: Vec::new(),
            together,
        };
        if together {
            // Every device creates the library and marks offline under its own id: a new
            // annotation of its own, then its colour (#41).
            for n in 0..count {
                let number = u8::try_from(n + 1).expect("device");
                sim.write(n, 0, number, 0);
                sim.write(n, 1, number, number);
            }
            assert_eq!(
                sim.written.len(),
                2 * count,
                "a device could not mark offline"
            );
            sim.world.settle();
            // The devices that lost read the id of the library anew; their lines stay in
            // the logs and come into every local state.
            for device in &mut sim.devices {
                device.store = None;
                device.store().expect("open after sync");
            }
        } else {
            // The first device creates the library, the others find it.
            sim.devices[0].store().expect("first device");
            sim.world.settle();
            for device in &mut sim.devices[1..] {
                device.store().expect("open");
            }
        }
        sim.world.settle();
        sim
    }

    fn set_clocks(&self, time: u64) {
        for device in &self.devices {
            device.clock.set(NOV + time + device.skew);
        }
    }

    fn device(&self, device: usize) -> usize {
        device % self.devices.len()
    }

    fn act(&mut self, action: &Action) {
        match *action {
            Action::Write {
                device,
                kind,
                object,
                value,
            } => self.write(self.device(device), kind, object, value),
            Action::Upload { device, pick } => self.world.upload(self.device(device), pick),
            Action::Download { device, pick } => self.world.download(self.device(device), pick),
            Action::Deliver { pick, piece } => self.world.deliver(pick, piece),
            Action::Revert { device, pick } => self.world.revert(self.device(device), pick),
            Action::Evict { device, pick } => self.world.evict(self.device(device), pick),
            Action::Online { device, online } => {
                self.world.set_online(self.device(device), online);
            }
            Action::Refresh { device } => {
                let n = self.device(device);
                if let Some(store) = self.devices[n].store() {
                    check(&store.refresh().expect("refresh"));
                }
            }
            Action::Restart { device } => {
                let n = self.device(device);
                let device = &mut self.devices[n];
                device.store = None;
                // The app reads its ids anew from `device.json`, the earlier ones as well
                // (#254).
                device.identity = Arc::new(
                    DeviceIdentity::open(&device.folder.path().join("data")).expect("identity"),
                );
                device.store();
            }
            Action::Advance { ms } => {
                if self.time + ms <= MAX_TIME {
                    self.time += ms;
                    self.set_clocks(self.time);
                }
            }
        }
    }

    /// Writes one change on `device`: 0 a new annotation (`put`), 1 its colour, 2 its note
    /// text, 3 a tag added, 4 a tag removed (skipped without an addition), 5 into the
    /// trash, 6 back from it, 7 an anchor in one of two file versions, 8 deleted for good;
    /// all on annotation `number`.
    fn write(&mut self, device: usize, kind: u8, number: u8, value: u8) {
        let Some(store) = self.devices[device].store() else {
            return;
        };
        let n = annotation(number);
        let annotation_change = |op: Op, data: Option<serde_json::Value>| {
            change(op, ObjectType::Annotation, n, data.map(object))
        };
        let tag = TAGS[usize::from(value) % TAGS.len()];
        let change = match kind {
            0 => change(
                Op::Put,
                ObjectType::Annotation,
                n,
                Some(annotation_data(n, doc(), None)),
            ),
            1 => annotation_change(
                Op::Patch,
                Some(json!({ "aa:style": {
                    "kind": "highlight",
                    "color": COLORS[usize::from(value) % COLORS.len()],
                } })),
            ),
            2 => annotation_change(
                Op::Patch,
                Some(json!({ "body": body(&format!("Notiz {value}")) })),
            ),
            3 => annotation_change(Op::Add, Some(json!({ "value": tag }))),
            4 => {
                let adds = store
                    .object(&ObjectType::Annotation, n)
                    .expect("object")
                    .map(|state| state.tag_adds(tag))
                    .unwrap_or_default();
                if adds.is_empty() {
                    return;
                }
                annotation_change(Op::Remove, Some(json!({ "value": tag, "adds": adds })))
            }
            5 => annotation_change(Op::Del, None),
            6 => annotation_change(Op::Restore, None),
            7 => {
                let sha = if value.is_multiple_of(2) { SHA } else { SHA2 };
                let (id, data) = anchor_data(n, sha);
                change(Op::Put, ObjectType::Anchor, id, Some(data))
            }
            _ => annotation_change(Op::Purge, None),
        };
        match store.write(change) {
            Ok(written) => {
                assert_eq!(written.cache_error, None);
                self.written.push(written.appended);
            }
            Err(StoreError::NotDownloaded(_)) => {}
            Err(err) => panic!("write: {err}"),
        }
    }

    /// Syncs everything, lets every device write once more (no store may stay stuck after
    /// a sync) and reads the logs on every device until nothing changes any more. Clocks
    /// go on by 25 hours first, and again while a log waits at a line in transfer, so that
    /// a piece of a line in a conflict copy goes into quarantine.
    fn finish(&mut self) {
        let mut time = self.time + 25 * HOUR;
        self.set_clocks(time);
        self.world.settle();
        for n in 0..self.devices.len() {
            let before = self.written.len();
            self.write(n, 2, 1, u8::try_from(n).expect("device"));
            assert_eq!(self.written.len(), before + 1, "device {n} cannot write");
        }
        for _ in 0..6 {
            self.world.settle();
            let before = self.world.fingerprint();
            let mut quiet = true;
            let mut waiting = false;
            for device in &mut self.devices {
                let store = device.store().expect("open after sync");
                let refreshed = store.refresh().expect("refresh");
                check(&refreshed);
                waiting |= !refreshed.waiting.is_empty();
                quiet &= refreshed.lines == 0
                    && refreshed.waiting.is_empty()
                    && refreshed.evicted.is_empty()
                    && refreshed.unreadable.is_empty();
            }
            if quiet && self.world.fingerprint() == before {
                self.time = time;
                return;
            }
            if waiting {
                time += 25 * HOUR;
                self.set_clocks(time);
            }
        }
        panic!("the devices do not come to rest");
    }

    /// The local state built from every confirmed line alone.
    fn reference(&self) -> Vec<Row> {
        let files = FakeFiles::default();
        for appended in &self.written {
            let mut text = appended.line.encode();
            text.push('\n');
            files.add(&appended.path, text.as_bytes());
        }
        let folder = Folder::new("sync-sim-reference");
        let mut state = LocalState::open(folder.path(), None).expect("reference");
        let refreshed = state
            .refresh(&files, None, NOV + self.time + MAX_SKEW)
            .expect("reference refresh");
        assert!(refreshed.waiting.is_empty() && refreshed.quarantined == 0);
        rows(&state)
    }

    fn check_end(&self) {
        assert!(self.world.even(), "copies differ from the cloud");
        let data = self.world.cloud(DATA_FOLDER);
        let kept = data.get(LIBRARY_FILE).expect("library.json in the cloud");
        assert_eq!(
            kept.iter().filter(|byte| **byte == b'\n').count(),
            1,
            "library.json has one line"
        );
        // The service may copy one lost version more than once (in the cloud and on the
        // device), so the versions count, not the files.
        let lost: BTreeSet<&Vec<u8>> = data
            .iter()
            .filter(|(path, _)| path.starts_with("Amiscara Annotate/library (Konflikt"))
            .map(|(_, bytes)| bytes)
            .collect();
        let most = if self.together {
            self.devices.len() - 1
        } else {
            0
        };
        assert!(
            lost.len() <= most && !lost.contains(kept),
            "{} lost versions of library.json",
            lost.len()
        );
        let id = read_library_id(&*self.devices[0].files).expect("id");
        assert!(id.is_some());
        for (n, device) in self.devices.iter().enumerate() {
            assert_eq!(
                read_library_id(&*device.files).expect("id"),
                id,
                "device {n}"
            );
        }
        let reference = self.reference();
        for (n, device) in self.devices.iter().enumerate() {
            let store = device.store.as_ref().expect("store");
            let state = store.state.lock().expect("state");
            let own = rows(&state);
            if own != reference {
                let at = own
                    .iter()
                    .zip(&reference)
                    .position(|(a, b)| a != b)
                    .unwrap_or_else(|| own.len().min(reference.len()));
                panic!(
                    "device {n} differs from the reference at row {at} ({} rows, reference {}):\n\
                     device:    {:?}\nreference: {:?}",
                    own.len(),
                    reference.len(),
                    own.get(at),
                    reference.get(at)
                );
            }
            for entry in state.quarantine().expect("quarantine") {
                assert!(
                    matches!(
                        entry.reason,
                        QuarantineReason::Rest | QuarantineReason::Damaged
                    ),
                    "device {n}: {entry:?}"
                );
            }
        }
        self.check_new_device(&reference);
        // Every conflict copy of a log of a device is taken over and gone (#186): its
        // lines are in the reference all the same.
        for (n, device) in self.devices.iter().enumerate() {
            let store = device.store.as_ref().expect("store");
            for id in store.own_ids().expect("ids") {
                let prefix = format!("{LOG_FOLDER}{id}/");
                for path in self.world.cloud(&prefix).into_keys() {
                    let name = &path[prefix.len()..];
                    assert!(
                        crate::log::month_key(name).is_some() || super::adopt::is_adopted(name),
                        "device {n}: copy left {path}"
                    );
                }
            }
        }
        // The sync check (#36): every device wrote its entry today, under the id it writes
        // under, and sees no silent device and no missing changes.
        for (n, device) in self.devices.iter().enumerate() {
            let store = device.store.as_ref().expect("store");
            let status = store.sync_status().expect("sync status");
            let this = &status.devices[0];
            assert!(
                this.this && this.entry == EntryState::Ok && this.inactive_days == Some(0),
                "device {n}: {this:?}"
            );
            for other in &status.devices {
                assert!(
                    !other.silent && other.gaps.is_empty(),
                    "device {n}: {other:?}"
                );
            }
        }
        let cloud: BTreeSet<Vec<u8>> = self
            .world
            .cloud(LOG_FOLDER)
            .into_values()
            .flat_map(|bytes| {
                bytes
                    .split(|byte| *byte == b'\n')
                    .map(<[u8]>::to_vec)
                    .collect::<Vec<_>>()
            })
            .collect();
        // Two lines of one device with the same time would be merged by their text, not
        // by their order.
        let mut times = std::collections::BTreeMap::new();
        for appended in &self.written {
            let text = appended.line.encode();
            if let Some(other) = times.insert(appended.line.hlc, text.clone()) {
                assert!(
                    other == text,
                    "two lines with the same time: {other} and {text}"
                );
            }
            assert!(
                cloud.contains(text.as_bytes()),
                "line missing in the cloud: {text}"
            );
        }
    }
}

impl Sim {
    /// A new device on a copy of the cloud (#38): it starts from the latest usable
    /// compacted state, reads only the rest of the logs and comes to the reference state.
    /// Without devices that created the library at once, every compacted state in the
    /// cloud belongs to the library, so one is taken over whenever there is one.
    fn check_new_device(&self, reference: &[Row]) {
        let files = Arc::new(FakeFiles::default());
        for (path, bytes) in self.world.cloud("") {
            files.put(&path, &bytes);
        }
        let folder = Folder::new("sync-sim-new");
        let identity =
            Arc::new(DeviceIdentity::open(&folder.path().join("data")).expect("identity"));
        let clock = Arc::new(ManualClock::new(NOV + self.time + MAX_SKEW));
        let store = LibraryStore::open(
            files as Arc<dyn LibraryFiles>,
            identity,
            clock as Arc<dyn WallClock>,
            &folder.path().join("cache"),
        )
        .expect("new device");
        let pass = store.take_opening_pass().expect("opening pass");
        if !self.together {
            assert_eq!(
                pass.started_from.is_some(),
                !self.world.cloud(STATE_FOLDER).is_empty(),
                "new device: {pass:?}"
            );
        }
        let state = store.state.lock().expect("state");
        assert!(
            rows(&state) == reference,
            "the new device (from {:?}) differs from the reference",
            pass.started_from
        );
    }
}

/// A pass over the logs must neither fail nor stop deleting or joining.
fn check(refreshed: &Refreshed) {
    assert_eq!(refreshed.entry_error, None);
    assert_eq!(refreshed.purge_error, None);
    assert_eq!(refreshed.join_error, None);
    assert_eq!(refreshed.purged, 0);
    assert_eq!(refreshed.adopt_error, None);
}

fn run(count: usize, skews: &[u64], actions: &[Action], together: bool) {
    let mut sim = Sim::new(count, skews, together);
    for action in actions {
        sim.act(action);
    }
    sim.finish();
    sim.check_end();
}

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        failure_persistence: Some(Box::new(FileFailurePersistence::WithSource(
            "proptest-regressions",
        ))),
        ..ProptestConfig::with_cases(cases)
    }
}

proptest! {
    #![proptest_config(config(ProptestConfig::default().cases))]

    /// The first device creates the library. Without a parameter for that, so every saved
    /// seed gives exactly the run it was saved for.
    #[test]
    fn devices_reach_the_same_state(
        count in 2..=4_usize,
        skews in vec(0..=MAX_SKEW, 4),
        actions in actions(),
    ) {
        run(count, &skews, &actions, false);
    }

    /// Every device creates the library at once (#157).
    #[test]
    fn devices_that_create_the_library_at_once_reach_the_same_state(
        count in 2..=4_usize,
        skews in vec(0..=MAX_SKEW, 4),
        actions in actions(),
    ) {
        run(count, &skews, &actions, true);
    }
}

proptest! {
    #![proptest_config(config(10_000))]

    /// The long run of `scripts/sync-sim.sh`, both ways of creating the library mixed.
    #[test]
    #[ignore = "long run, scripts/sync-sim.sh"]
    fn devices_reach_the_same_state_long(
        count in 2..=4_usize,
        skews in vec(0..=MAX_SKEW, 4),
        actions in actions(),
        // Last, so the saved seeds still give the same devices, clocks and actions.
        together in any::<bool>(),
    ) {
        run(count, &skews, &actions, together);
    }
}
