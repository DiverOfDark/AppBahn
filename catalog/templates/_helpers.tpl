{{- /* Fails unless the value (the second item), named by the first, is a
DNS name, such as apps.example.com. */ -}}
{{- define "appbahn-templates.name" -}}
{{- $value := index . 1 -}}
{{- if not (and (kindIs "string" $value) (regexMatch "^[a-z0-9]([-a-z0-9]*[a-z0-9])?(\\.[a-z0-9]([-a-z0-9]*[a-z0-9])?)*$" $value)) -}}
{{- fail (printf "%s: %v is not a DNS name, such as apps.example.com" (index . 0) $value) -}}
{{- end -}}
{{- end -}}
{{- /* Fails unless the value (the second item), named by the first, is an
http or https URL of a host, with a port and a path or not, such as
http://garage.garage.svc:3900. */ -}}
{{- define "appbahn-templates.url" -}}
{{- $value := index . 1 -}}
{{- if not (and (kindIs "string" $value) (regexMatch "^https?://[A-Za-z0-9.-]+(:[0-9]+)?(/[A-Za-z0-9._~/-]*)?$" $value)) -}}
{{- fail (printf "%s: %v is not an http or https URL, such as http://garage.garage.svc:3900" (index . 0) $value) -}}
{{- end -}}
{{- end -}}
{{- /* Fails unless the value (the second item), named by the first, is a
region's name: letters, digits, - and _. */ -}}
{{- define "appbahn-templates.region" -}}
{{- $value := index . 1 -}}
{{- if not (and (kindIs "string" $value) (regexMatch "^[A-Za-z0-9_-]+$" $value)) -}}
{{- fail (printf "%s: %v is not a region's name, such as us-east-1" (index . 0) $value) -}}
{{- end -}}
{{- end -}}
{{- /* "on" when the map (the first item) does not set the name (the
second) to false; empty otherwise. */ -}}
{{- define "appbahn-templates.on" -}}
{{- $map := index . 0 | default dict -}}
{{- $name := index . 1 -}}
{{- if not (and (hasKey $map $name) (eq (toString (index $map $name)) "false")) }}on{{ end -}}
{{- end -}}
