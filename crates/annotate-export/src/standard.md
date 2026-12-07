---
title: "{{title}}"
{{#authors}}
author: "{{authors}}"
{{/authors}}
source: "{{link}}"
file: "{{file}}"
tags:
{{#tags}}
  - "{{tag}}"
{{/tags}}
exported: {{date}}
---

# {{title}}

Quelle: {{#authors}}{{authors}}: {{/authors}}{{title}} ([{{file}}]({{link}}))

{{#annotations}}
{{#quote}}
> {{quote}}
>
{{/quote}}
> [S. {{page}}]({{link}}){{#color_meaning}} · {{color_meaning}}{{/color_meaning}}{{#hashtags}} {{hashtags}}{{/hashtags}}{{#author}} · {{author}}{{/author}}{{#orphaned}} · verwaist{{/orphaned}}{{#generator}} · KI: {{generator}}{{/generator}}

{{#note}}
{{note}}

{{/note}}
{{/annotations}}
