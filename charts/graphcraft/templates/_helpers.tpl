{{/*
Chart name, fullname, labels and shared resource names.
*/}}
{{- define "graphcraft.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "graphcraft.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "graphcraft.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "graphcraft.selectorLabels" -}}
app.kubernetes.io/name: {{ include "graphcraft.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{- define "graphcraft.labels" -}}
helm.sh/chart: {{ include "graphcraft.chart" . }}
{{ include "graphcraft.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- with .Values.commonLabels }}
{{ toYaml . }}
{{- end }}
{{- end -}}

{{- define "graphcraft.image" -}}
{{- printf "%s:%s" .Values.image.repository (default .Chart.AppVersion .Values.image.tag) -}}
{{- end -}}

{{- define "graphcraft.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{- default (include "graphcraft.fullname" .) .Values.serviceAccount.name -}}
{{- else -}}
{{- default "default" .Values.serviceAccount.name -}}
{{- end -}}
{{- end -}}

{{/*
Name of the Secret imported with envFrom, or empty when none is configured.
*/}}
{{- define "graphcraft.secretName" -}}
{{- if .Values.existingSecret -}}
{{- .Values.existingSecret -}}
{{- else if .Values.secret.create -}}
{{- default (include "graphcraft.fullname" .) .Values.secret.name -}}
{{- end -}}
{{- end -}}

{{- define "graphcraft.persistenceClaimName" -}}
{{- default (include "graphcraft.fullname" .) .Values.persistence.existingClaim -}}
{{- end -}}

{{/*
Refuse configurations the single-writer filesystem backend cannot support.
*/}}
{{- define "graphcraft.validateValues" -}}
{{- if lt (int .Values.replicaCount) 1 -}}
{{- fail "replicaCount must be at least 1" -}}
{{- end -}}
{{- if and .Values.persistence.enabled (gt (int .Values.replicaCount) 1) -}}
{{- fail "replicaCount > 1 is not supported: GraphCraft Studio's filesystem backend is single-writer. Keep replicaCount=1, or set persistence.enabled=false for a disposable test instance." -}}
{{- end -}}
{{- if and .Values.persistence.enabled (ne (toString .Values.strategy.type) "Recreate") -}}
{{- fail "persistence.enabled=true requires strategy.type=Recreate: a ReadWriteOnce volume cannot be safely shared while the old pod is still running, and the filesystem backend is single-writer." -}}
{{- end -}}
{{- if not (has (toString .Values.strategy.type) (list "Recreate" "RollingUpdate")) -}}
{{- fail "strategy.type must be either Recreate or RollingUpdate" -}}
{{- end -}}
{{- if and .Values.existingSecret .Values.secret.create -}}
{{- fail "set only one of existingSecret and secret.create" -}}
{{- end -}}
{{- if not (has (toString .Values.auth.mode) (list "local" "oidc")) -}}
{{- fail "auth.mode must be either local or oidc" -}}
{{- end -}}
{{- end -}}
