{{/* The labels of the controller's objects. */}}
{{- define "appbahn.controller.labels" -}}
app.kubernetes.io/name: appbahn
app.kubernetes.io/component: controller
app.kubernetes.io/part-of: appbahn
{{- end }}

{{/* The labels of the UI's objects. */}}
{{- define "appbahn.ui.labels" -}}
app.kubernetes.io/name: appbahn-ui
app.kubernetes.io/component: ui
app.kubernetes.io/part-of: appbahn
{{- end }}

{{/* An image, by digest when one is given, else by its tag or the chart's
appVersion: include "appbahn.image" (list .Values.controller.image .) */}}
{{- define "appbahn.image" -}}
{{- $image := index . 0 -}}
{{- $root := index . 1 -}}
{{- if $image.digest -}}
{{ $image.repository }}@{{ $image.digest }}
{{- else -}}
{{ $image.repository }}:{{ $image.tag | default $root.Chart.AppVersion }}
{{- end }}
{{- end }}
