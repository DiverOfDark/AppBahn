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

{{/* The pod spec's fields both workloads share: the image's pull secrets,
the security context, and the component's nodeSelector, tolerations and
affinity: include "appbahn.pod" (list . .Values.<component>) */}}
{{- define "appbahn.pod" -}}
{{- with (index . 0).Values.imagePullSecrets -}}
imagePullSecrets:
  {{- toYaml . | nindent 2 }}
{{ end -}}
securityContext:
  runAsNonRoot: true
  seccompProfile:
    type: RuntimeDefault
{{- range $field := list "nodeSelector" "tolerations" "affinity" }}
{{- with index $ 1 $field }}
{{ $field }}:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- end }}
{{- end }}
