{{- define "agent-host.name" -}}
{{- $instance := required "instance is required" .Values.instance -}}
{{- if not (regexMatch "^[a-z0-9]([a-z0-9-]*[a-z0-9])?$" $instance) -}}
{{- fail "instance must be a DNS label" -}}
{{- end -}}
agent-host-{{ $instance }}
{{- end -}}

{{- define "agent-host.selector" -}}
app.kubernetes.io/name: agent-host
app.kubernetes.io/instance: {{ include "agent-host.name" . }}
{{- end -}}

{{- define "agent-host.labels" -}}
{{ include "agent-host.selector" . }}
app.kubernetes.io/part-of: agent-host
app.kubernetes.io/managed-by: {{ .Release.Service }}
proflyder.dev/agent-host-instance: {{ .Values.instance | quote }}
{{- end -}}
