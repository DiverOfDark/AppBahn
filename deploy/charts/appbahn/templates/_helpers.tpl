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

{{/* The image, by digest when one is given, else by its tag or the chart's
appVersion: include "appbahn.image" . */}}
{{- define "appbahn.image" -}}
{{- if .Values.image.digest -}}
{{ .Values.image.repository }}@{{ .Values.image.digest }}
{{- else -}}
{{ .Values.image.repository }}:{{ .Values.image.tag | default .Chart.AppVersion }}
{{- end }}
{{- end }}
