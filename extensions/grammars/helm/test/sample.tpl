{{/* A chart's Deployment, with the helpers it uses defined first. */}}
{{- define "app.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "app.labels" -}}
app.kubernetes.io/name: {{ include "app.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | quote }}
{{- end }}

# The workload itself.
apiVersion: apps/v1
kind: Deployment
metadata:
  name: {{ include "app.name" . }}
  namespace: {{ $.Release.Namespace | quote }}
  labels:
    {{- include "app.labels" . | nindent 4 }}
  annotations:
    checksum/config: {{ include (print $.Template.BasePath "/configmap.yaml") . | sha256sum }}
spec:
  replicas: {{ .Values.replicaCount | default 2 }}
  revisionHistoryLimit: 10
  selector:
    matchLabels:
      app.kubernetes.io/name: {{ include "app.name" . }}
  template:
    metadata:
      labels:
        {{- include "app.labels" . | nindent 8 }}
        tier: "backend"
    spec:
      containers:
        - name: {{ .Chart.Name }}
          image: "{{ .Values.image.repository }}:{{ .Values.image.tag | default .Chart.AppVersion }}"
          imagePullPolicy: {{ .Values.image.pullPolicy }}
          args:
            - --port=8080
            - --verbose
          ports:
            - name: http
              containerPort: 8080
              protocol: TCP
          env:
            - name: DATABASE_URL
              value: {{ required "values.database.url is required" .Values.database.url | quote }}
            {{- range $k, $v := .Values.env }}
            - name: {{ $k | upper }}
              value: {{ $v | toString | squote }}
            {{- end }}
          {{- with .Values.resources }}
          resources:
            {{- toYaml . | nindent 12 }}
          {{- end }}
          {{- if .Values.probes.enabled }}
          livenessProbe:
            httpGet:
              path: /healthz
              port: http
            initialDelaySeconds: 5
          {{- else }}
          # Probes are off for this release.
          {{- end }}
          command:
            - /bin/sh
            - -c
            - |
              echo "starting {{ .Release.Name }}"
              exec /app/server
      {{- if and .Capabilities.APIVersions (hasKey .Values "nodeSelector") }}
      nodeSelector:
        {{- toYaml .Values.nodeSelector | nindent 8 }}
      {{- end }}
{{- if .Values.ingress.enabled }}
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: {{ include "app.name" . }}
spec:
  ingressClassName: {{ .Values.ingress.className | default "nginx" }}
  rules:
    {{- range .Values.ingress.hosts }}
    - host: {{ .host | lower | quote }}
      http:
        paths:
          - path: /
            pathType: Prefix
    {{- end }}
{{- else }}
# No ingress: {{ ternary "enabled" "disabled" false }}.
{{- end }}
{{- $config := dict "debug" true "level" 3 }}
{{- $_ := set $config "files" (.Files.Get "config.ini" | b64enc) }}
data: {{ toJson $config | quote }}
{{- if empty .Values.serviceAccount }}{{ fail "a service account is required" }}{{ end }}
