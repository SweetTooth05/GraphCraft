# GraphCraft Studio Helm chart

Deploys [GraphCraft Studio](../../README.md) as a single-replica internal data
platform: one container serving the web UI and API on port `8790`, with all
platform state on a PersistentVolumeClaim mounted at `/data`.

> **Single-writer backend.** GraphCraft Studio persists `platform.json`,
> `jobs.json`, workspace data and audit logs on a local filesystem. The chart
> therefore defaults to `replicaCount: 1`, a `ReadWriteOnce` PVC and the
> `Recreate` strategy, and refuses to render more than one replica (or a
> non-`Recreate` strategy) while persistence is enabled. Scaling out requires
> the storage/state changes in
> [docs/self-hosting-platform.md](../../docs/self-hosting-platform.md), not a
> higher replica count.

## Requirements

- Kubernetes 1.24+ (Ingress uses `networking.k8s.io/v1`)
- Helm 3.8+
- A StorageClass that supports `ReadWriteOnce`
- An image containing the `graphcraft-studio` binary. Use your registry path:

```bash
helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft --create-namespace \
  --set image.repository=registry.example.com/platform/graphcraft-studio \
  --set image.tag=0.1.0
```

The default `image.repository` is `graphcraft-studio` and the default tag is
the chart `appVersion`, so a local image build works without overrides.

## Quick start (local auth)

Local auth makes every request the `Local operator` admin. It is for evaluation
and trusted networks only.

```bash
helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft --create-namespace \
  --set image.repository=registry.example.com/platform/graphcraft-studio \
  --set image.tag=0.1.0

kubectl -n graphcraft port-forward svc/graphcraft 8790:8790
# http://127.0.0.1:8790/
```

## OIDC install

Provider definitions (issuer, client id, scopes and group names) live in
`platform.json` inside `/data` and are edited during a maintenance window with
the Deployment scaled to zero; there is no provider CRUD API yet. The chart
supplies the process-wide switches and the client secrets:

| Setting | Env var | Chart value |
| --- | --- | --- |
| Auth mode | `GRAPHCRAFT_AUTH` | `auth.mode` (`local` or `oidc`) |
| Bootstrap admin | `GRAPHCRAFT_ADMIN_EMAIL` | `auth.adminEmail` |
| Secure cookies | `GRAPHCRAFT_COOKIE_SECURE` | `auth.cookieSecure` |
| Provider client secret | whatever `client_secret_env` names | `existingSecret` / `extraEnv` |

The redirect URI to register with every provider is:

```
https://<your-base-url>/auth/callback
```

### Secrets

Create the Secret outside Helm (sealed-secrets, External Secrets Operator,
Vault CSI, or a manual `kubectl create secret`) and reference it. Every key is
imported with `envFrom`, so the key name is the environment variable name:

```bash
kubectl -n graphcraft create secret generic graphcraft-oidc \
  --from-literal=OKTA_CLIENT_SECRET='...' \
  --from-literal=AZURE_CLIENT_SECRET='...' \
  --from-literal=GOOGLE_CLIENT_SECRET='...'

helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft \
  --set image.repository=registry.example.com/platform/graphcraft-studio \
  --set image.tag=0.1.0 \
  --set auth.mode=oidc \
  --set auth.adminEmail=platform-admin@example.com \
  --set auth.cookieSecure=true \
  --set existingSecret=graphcraft-oidc
```

Use `extraEnv` instead when only selected keys should be projected:

```yaml
extraEnv:
  - name: OKTA_CLIENT_SECRET
    valueFrom:
      secretKeyRef:
        name: graphcraft-oidc
        key: okta-client-secret
```

Never put a client secret in `values.yaml`. `secret.create` and
`secret.stringData` exist only for throwaway labs; Helm stores release values,
so treat anything placed there as disclosed. `existingSecret` and
`secret.create` are mutually exclusive and the chart fails if both are set.

Changing a Secret does not restart the pod automatically. Roll the Deployment
after rotating credentials:

```bash
kubectl -n graphcraft rollout restart deployment/graphcraft
```

### Ingress

The app is served from `/` and owns `/auth/callback`, so route the whole host
without path rewrites. Use a values file rather than `--set` array indexes,
which replace list items:

```yaml
# values-production.yaml
image:
  repository: registry.example.com/platform/graphcraft-studio
  tag: "0.1.0"

auth:
  mode: oidc
  adminEmail: platform-admin@example.com
  cookieSecure: true

existingSecret: graphcraft-oidc

ingress:
  enabled: true
  className: nginx
  annotations:
    nginx.ingress.kubernetes.io/proxy-body-size: 64m
    # Raise timeouts if agent/plugin calls are long-running.
    nginx.ingress.kubernetes.io/proxy-read-timeout: "300"
    nginx.ingress.kubernetes.io/proxy-send-timeout: "300"
  hosts:
    - host: graphcraft.example.com
      paths:
        - path: /
          pathType: Prefix
  tls:
    - secretName: graphcraft-tls
      hosts:
        - graphcraft.example.com
```

```bash
helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft --create-namespace \
  -f values-production.yaml
```

Set `auth.cookieSecure=true` for any HTTPS base URL; otherwise the session
cookie is sent without the `Secure` attribute.

## Storage and backup

`persistence.enabled=true` creates a `ReadWriteOnce` PVC (default `20Gi`) and
mounts it at `/data`. Set `persistence.existingClaim` to use a pre-created
claim, or `persistence.storageClass` to pin a class. `persistence.enabled=false`
uses an `emptyDir` and loses all state on pod deletion; it is only for demos.

`/data` holds:

```
platform.json      auth providers, workspaces, memberships
jobs.json          durable job queue
workspaces/<id>/   warehouse, pipelines, streams, reports, agent config,
                   secrets.json, audit.jsonl
plugins/<id>/      installed plugin code and manifests
backups/           admin-created workspace copies
```

The client secrets are environment variables and are **not** in `/data`, so a
restore needs the same Secret. For a consistent backup, take a volume snapshot
of the PVC, or scale the Deployment to zero before copying `/data`. Do not copy
the volume while the pod is writing. Full procedure:
[docs/self-hosting-platform.md](../../docs/self-hosting-platform.md).

## Plugins

Plugins are installed under `/data/plugins` and executed as child processes by
the Studio process. They are **trusted local code**: they run inside the same
container, with the same uid, network access and mounted volume. Capability
strings are declared metadata, not an OS sandbox. Install only reviewed code.
The stock Dockerfile includes Python 3 for Python plugins. Other runtimes
(Node, JVM, SAP RFC sidecars) must be added to a derived image. See the platform
doc for details.

## Values

| Key | Default | Description |
| --- | --- | --- |
| `replicaCount` | `1` | Must stay `1` while persistence is enabled. |
| `image.repository` | `graphcraft-studio` | Image repository. |
| `image.tag` | `""` | Image tag; defaults to `appVersion`. |
| `image.pullPolicy` | `IfNotPresent` | Image pull policy. |
| `imagePullSecrets` | `[]` | Registry pull secrets. |
| `nameOverride` / `fullnameOverride` | `""` | Name overrides. |
| `commonLabels` | `{}` | Extra labels on every object. |
| `serviceAccount.create` | `true` | Create a ServiceAccount. |
| `serviceAccount.name` | `""` | Existing ServiceAccount name. |
| `serviceAccount.automountServiceAccountToken` | `false` | The app needs no API token. |
| `serviceAccount.annotations` | `{}` | e.g. IRSA/Workload Identity annotations. |
| `podAnnotations` / `podLabels` | `{}` | Extra pod metadata. |
| `podSecurityContext` | non-root, uid/gid/fsGroup `10001`, `RuntimeDefault` | Pod security. |
| `securityContext` | non-root, read-only root, no caps | Container security. |
| `containerPort` | `8790` | App listen port; probes target the named `http` port. |
| `terminationGracePeriodSeconds` | `30` | Graceful shutdown. |
| `auth.mode` | `local` | `local` or `oidc`; validates the value. |
| `auth.adminEmail` | `""` | Bootstrap platform admin email. |
| `auth.cookieSecure` | `false` | Set `true` behind HTTPS. |
| `env` | `{}` | Plain name/value map, or a list of full EnvVar objects (for `valueFrom`). |
| `extraEnv` | `[]` | Full EnvVar objects, for `secretKeyRef`. |
| `extraEnvFrom` | `[]` | Extra `envFrom` sources. |
| `existingSecret` | `""` | Secret imported with `envFrom`. |
| `secret.create` | `false` | Lab-only chart-managed Secret. |
| `secret.name` | `""` | Name for the chart-managed Secret. |
| `secret.stringData` / `secret.data` | `{}` | Lab-only secret payload. |
| `service.type` | `ClusterIP` | Service type. |
| `service.port` | `8790` | Service port. |
| `service.annotations` | `{}` | Service annotations. |
| `ingress.enabled` | `false` | Create an Ingress. |
| `ingress.className` | `""` | IngressClass. |
| `ingress.annotations` | `{}` | Ingress controller annotations. |
| `ingress.hosts` | `graphcraft.internal` | Hosts and paths (`/`, `Prefix`). |
| `ingress.tls` | `[]` | TLS host/secret list. |
| `persistence.enabled` | `true` | Use a PVC at `/data`. |
| `persistence.existingClaim` | `""` | Pre-created PVC. |
| `persistence.storageClass` | `""` | StorageClass; empty uses default. |
| `persistence.accessModes` | `[ReadWriteOnce]` | Access modes. |
| `persistence.size` | `20Gi` | Requested size. |
| `persistence.selector` | `{}` | Optional PV selector. |
| `persistence.keepOnUninstall` | `true` | Adds `helm.sh/resource-policy: keep` so uninstalling does not delete data. |
| `persistence.annotations` | `{}` | PVC annotations. |
| `probes.*` | `/api/health` | Startup, readiness and liveness probes. |
| `resources.requests` | `100m` / `256Mi` | CPU/memory requests. |
| `resources.limits.memory` | `1Gi` | Memory limit; no CPU limit by default. |
| `strategy.type` | `Recreate` | Required for the RWO single-writer volume; the chart rejects `RollingUpdate` when persistence is enabled. |
| `nodeSelector` / `tolerations` / `affinity` | `{}` / `[]` / `{}` | Scheduling. |
| `extraArgs` | `[]` | Extra CLI flags after `--root/--host/--port`. |

## Upgrade, rollback, uninstall

```bash
# Render and inspect before applying
helm template graphcraft ./charts/graphcraft -n graphcraft -f values-production.yaml

# Upgrade (or first install)
helm upgrade --install graphcraft ./charts/graphcraft -n graphcraft -f values-production.yaml

# Roll back
helm history graphcraft -n graphcraft
helm rollback graphcraft -n graphcraft <revision>
```

`helm uninstall` deletes the Deployment, Service, Ingress and ServiceAccount.
The chart-managed PVC carries `helm.sh/resource-policy: keep`, so the data
survives by default; set `persistence.keepOnUninstall=false` to have Helm delete
it. Delete the PVC explicitly once you no longer need the data. A `Recreate`
upgrade restarts the pod and drops in-memory sessions, so users sign in again.

## Validation

```bash
helm lint ./charts/graphcraft
helm template graphcraft ./charts/graphcraft -n graphcraft -f values-production.yaml >/dev/null
helm template graphcraft ./charts/graphcraft -n graphcraft --set replicaCount=2
# expected: fails with the single-writer message
```
