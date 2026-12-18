{{- /* "on" when the map (the first item) does not set the name (the
second) to false; empty otherwise. */ -}}
{{- define "appbahn-templates.on" -}}
{{- $map := index . 0 | default dict -}}
{{- $name := index . 1 -}}
{{- if not (and (hasKey $map $name) (eq (toString (index $map $name)) "false")) }}on{{ end -}}
{{- end -}}
