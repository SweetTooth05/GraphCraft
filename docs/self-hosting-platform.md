# Self-hosting GraphCraft Studio

GraphCraft Studio is the self-hosted server for GraphCraft's internal data
platform: one Rust process serves the web UI and API, owns the workspace data
under a single root directory, authenticates users through OIDC, enforces
workspace-scoped RBAC, runs a durable job worker and hosts agent-authored
plugins.

This guide covers deploying it with the Helm chart in
[`charts/graphcraft`](../charts/graphcraft), configuring Okta, Microsoft Entra
and Google, operating the workspace/RBAC model, handling secrets and plugins,
backing up `/data`, and the current single-node limits.

> **Current deployment model: one writer, one node.** The platform state is a
> set of JSON files and workspace directories on a local filesystem, protected
> by in-process locks and atomic file writes. Run exactly one Studio pod per
> `/data` volume. The chart enforces `replicaCount: 1` with a `ReadWriteOnce`
> PVC and the `Recreate` strategy. See [Single-writer storage](#single-writer-storage)
> and [Scaling path](#scaling-path).

## Contents

- [Architecture and state](#architecture-and-state)
- [Install and upgrade](#install-and-upgrade)
- [Configuration and secrets](#configuration-and-secrets)
- [OIDC setup](#oidc-setup)
  - [Common requirements](#common-requirements)
  - [Okta](#okta)
  - [Microsoft Entra ID](#microsoft-entra-id)
  - [Google](#google)
  - [Generic OIDC](#generic-oidc)
  - [Bootstrap admin and first login](#bootstrap-admin-and-first-login)
- [Workspaces and RBAC](#workspaces-and-rbac)
- [Plugins and trusted code](#plugins-and-trusted-code)
- [Backup and restore](#backup-and-restore)
- [Single-writer storage](#single-writer-storage)
- [Scaling path](#scaling-path)
- [Operations](#operations)
- [Known limitations](#known-limitations)

## Architecture and state

The container runs:

```
graphcraft-studio --root /data --host 0.0.0.0 --port 8790
```

Everything durable lives under `/data`:

```
/data/
  platform.json                 auth providers, workspaces, memberships
  jobs.json                     durable job queue (atomic JSON writes)
  plugins/
    <plugin-id>/manifest.json
    <plugin-id>/...             copied plugin files
  workspaces/
    <workspace-id>/
      warehouse/                lakehouse tables and metadata
      streams/ pipelines/ reports/ agent.json secrets.json
      audit.jsonl               append-only audit trail
  backups/                      admin-created workspace copies
```

Not in `/data`:

- OIDC client secrets, model API keys and other process environment secrets.
  They come from Kubernetes Secrets and must be restored separately.
- Sessions. Sessions are in-memory and are lost on restart, so users sign in
  again after an upgrade or pod move.
- The binary and web assets, which are baked into the image.

The chart creates a Deployment, Service, optional Ingress, optional PVC,
ServiceAccount and (lab-only) Secret. Probes call the unauthenticated
`GET /api/health` endpoint.

## Install and upgrade

### Prerequisites

- Kubernetes 1.24+ and Helm 3.8+
- A StorageClass with `ReadWriteOnce` support
- An image that contains `graphcraft-studio`. Point `image.repository` at your
  registry; the stock `Dockerfile` produces a Debian image with the binary and Python 3 for plugins.
- TLS termination in front of the Service. OIDC sessions should never travel
  over plain HTTP outside localhost port-forwarding.

### Create the namespace and secret

Provider client secrets are consumed as environment variables. The chart's
`existingSecret` is imported with `envFrom`, so each key becomes an env var.
The names must match the `client_secret_env` values in `platform.json`.

```bash
kubectl create namespace graphcraft

kubectl -n graphcraft create secret generic graphcraft-oidc \
  --from-literal=OKTA_CLIENT_SECRET='<okta-client-secret>' \
  --from-literal=AZURE_CLIENT_SECRET='<entra-client-secret>' \
  --from-literal=GOOGLE_CLIENT_SECRET='<google-client-secret>'
```

For External Secrets Operator, sealed-secrets or Vault, create the same Secret
name/keys with your controller. Do not put client secrets in a values file.

### Production values

```yaml
# values-production.yaml
image:
  repository: registry.example.com/platform/graphcraft-studio
  tag: "0.1.0"

auth:
  mode: oidc
  adminEmail: platform-admin@example.com   # must match the IdP email claim
  cookieSecure: true                       # required for HTTPS base URLs

existingSecret: graphcraft-oidc

ingress:
  enabled: true
  className: nginx
  annotations:
    nginx.ingress.kubernetes.io/proxy-body-size: 64m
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

persistence:
  size: 50Gi
  storageClass: fast-ssd

resources:
  requests:
    cpu: 500m
    memory: 1Gi
  limits:
    memory: 4Gi
```

### Install

```bash
helm lint ./charts/graphcraft

helm template graphcraft ./charts/graphcraft \
  --namespace graphcraft \
  -f values-production.yaml >/dev/null

helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft --create-namespace \
  -f values-production.yaml

kubectl -n graphcraft rollout status deployment/graphcraft --timeout=5m
kubectl -n graphcraft get pvc
curl -fsS https://graphcraft.example.com/api/health
```

For a quick evaluation without OIDC and without an Ingress:

```bash
helm upgrade --install graphcraft ./charts/graphcraft \
  --namespace graphcraft --create-namespace \
  --set image.repository=registry.example.com/platform/graphcraft-studio \
  --set image.tag=0.1.0

kubectl -n graphcraft port-forward svc/graphcraft 8790:8790
# http://127.0.0.1:8790/ — Local operator, admin everywhere.
```

Local mode is for development only. Never expose it to an untrusted network.

### Upgrade, rollback, uninstall

```bash
# Render and diff before applying
helm template graphcraft ./charts/graphcraft -n graphcraft -f values-production.yaml

# Upgrade
helm upgrade graphcraft ./charts/graphcraft -n graphcraft -f values-production.yaml

# Roll back
helm history graphcraft -n graphcraft
helm rollback graphcraft -n graphcraft <revision>
```

Take a backup before every upgrade (see [Backup and restore](#backup-and-restore)).
`Recreate` means a short outage and a new pod; in-memory sessions are dropped.

`helm uninstall` removes the Deployment, Service, Ingress and ServiceAccount.
The chart-managed PVC is annotated `helm.sh/resource-policy: keep`, so the
data survives an uninstall by default (`persistence.keepOnUninstall: false`
opts into deletion). Keep the PVC if you plan to reinstall with the same
release name, or restore it into a new claim.

## Configuration and secrets

### Environment variables

| Variable | Purpose |
| --- | --- |
| `GRAPHCRAFT_AUTH` | `local` or `oidc`. `local` authenticates every request as the Local operator with admin everywhere. `oidc` requires a provider login. |
| `GRAPHCRAFT_ADMIN_EMAIL` | Bootstrap platform admin. Auto-provisioned as admin on first successful login and used as the fallback administrator. |
| `GRAPHCRAFT_COOKIE_SECURE` | `true` adds the `Secure` attribute to the `gc_session` cookie. Set `true` whenever the base URL is HTTPS. |
| `<PROVIDER>_CLIENT_SECRET` | Client secret for a provider. The exact name is whatever that provider's `client_secret_env` says in `platform.json`. |
| `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`, `GEMINI_API_KEY` | Optional model provider keys for the agent. |

`GRAPHCRAFT_AUTH`, `GRAPHCRAFT_ADMIN_EMAIL` and `GRAPHCRAFT_COOKIE_SECURE` are
set from `auth.mode`, `auth.adminEmail` and `auth.cookieSecure` in the chart.
Add other non-secret values through `env`, and secret-backed values through
`extraEnv`/`existingSecret`.

### Secret handling

Preferred, in order:

1. **External secret controller** (External Secrets Operator, Vault Secrets
   Operator, sealed-secrets) creates a Secret in the release namespace. Set
   `existingSecret` to its name; the chart imports all keys with `envFrom`.
2. **`extraEnv` with `secretKeyRef`** when only selected keys should reach the
   container. This avoids importing unrelated keys.
3. **`secret.create` + `secret.stringData`** only for a disposable lab. Helm
   stores release values, so a real credential placed here is effectively
   disclosed. `existingSecret` and `secret.create` are mutually exclusive.

The chart does not put secrets in `platform.json` and does not create OIDC
provider entries. `platform.json` stores only the client id and the *name* of
the env var holding the secret.

Rotate a provider secret by updating the Kubernetes Secret and restarting the
pod (there is no hot reload):

```bash
kubectl -n graphcraft create secret generic graphcraft-oidc \
  --from-literal=OKTA_CLIENT_SECRET='<new-secret>' \
  --dry-run=client -o yaml | kubectl apply -f -

kubectl -n graphcraft rollout restart deployment/graphcraft
kubectl -n graphcraft rollout status deployment/graphcraft
```

Plugin secrets are different: `workspaces/<id>/secrets.json` holds declared
plugin secret values on the PVC, and plugin subprocesses receive only the keys
declared in their manifest. That file is plain JSON on disk. Protect the PVC
with encryption at rest, restrict who can exec into the pod, and treat PVC
snapshots as secrets. The admin-only platform API and audit trail record
plugin actions, but they do not encrypt the file.

### Provider definitions

Providers are declared in `/data/platform.json`, which the process reads at
startup. There is no provider CRUD endpoint in the platform API, so treat this
as a maintenance-window operation:

1. Scale the Deployment to zero so nothing is writing.
2. Edit `platform.json` through a temporary pod or a copy of the volume.
3. Keep the `version` and the shape below.
4. Scale back to one replica and verify login.

```json
{
  "version": 1,
  "auth": {
    "mode": "oidc",
    "cookie_secure": true,
    "session_hours": 12,
    "bootstrap_admin": "platform-admin@example.com",
    "providers": [
      {
        "id": "okta",
        "label": "Okta",
        "kind": "okta",
        "issuer": "https://example.okta.com/oauth2/default",
        "client_id": "0oa...",
        "client_secret_env": "OKTA_CLIENT_SECRET",
        "scopes": ["openid", "profile", "email", "groups"],
        "admin_group": "graphcraft-admins",
        "editor_group": "graphcraft-editors"
      },
      {
        "id": "entra",
        "label": "Microsoft",
        "kind": "azure",
        "issuer": "https://login.microsoftonline.com/<tenant-id>/v2.0",
        "client_id": "<application-client-id>",
        "client_secret_env": "AZURE_CLIENT_SECRET",
        "scopes": ["openid", "profile", "email"],
        "admin_group": "<admin-group-object-id>",
        "editor_group": "<editor-group-object-id>"
      },
      {
        "id": "google",
        "label": "Google",
        "kind": "google",
        "issuer": "https://accounts.google.com",
        "client_id": "<client-id>.apps.googleusercontent.com",
        "client_secret_env": "GOOGLE_CLIENT_SECRET",
        "scopes": ["openid", "profile", "email"]
      }
    ]
  },
  "workspaces": [
    { "id": "default", "name": "Default", "created_at": 0, "created_by": "bootstrap" }
  ],
  "memberships": []
}
```

`GRAPHCRAFT_AUTH=oidc` and `auth.mode: oidc` should agree. Adding providers
also switches the app toward OIDC; keep the environment explicit so a missing
or malformed provider cannot silently fall back to local admin.

## OIDC setup

### Common requirements

- **Redirect URI:** `https://<base>/auth/callback` exactly. No trailing slash,
  no wildcard, no query string. The same URI is registered for every provider;
  the login `state` identifies which provider started the flow.
- **Flow:** Authorization Code with PKCE (S256). State and nonce are stored
  server-side for 10 minutes. The ID token signature is validated against the
  provider JWKS (RS256), along with `iss`, `aud`, `exp`, `iat` and `nonce`.
  Endpoints come from `<issuer>/.well-known/openid-configuration`.
- **Scopes:** `openid profile email`. Add `groups` where the provider supports
  it and you want automatic admin/editor mapping.
- **Claims used:** `sub` (stable subject), `email`, `name`, `picture`,
  `groups`. The subject is what memberships key on; changing the IdP subject
  mapping creates a new principal.
- **Email must be present and verified** by the IdP. The bootstrap admin and
  membership display use `email`.
- **HTTPS base URL:** terminate TLS at the Ingress or a load balancer, forward
  to the Service on port 8790, and keep `auth.cookieSecure=true`. The
  `gc_session` cookie is HttpOnly and SameSite=Lax.
- **No API tokens yet:** the current platform is session/OIDC only. Automation
  must use a browser session or the local admin mode in a trusted environment.

Role mapping is optional. Without `admin_group`/`editor_group`, a first-time
user becomes a **viewer on the default workspace**. The bootstrap admin email
becomes platform admin regardless. Memberships can then be adjusted through
the admin API/UI.

### Okta

1. In the Okta Admin Console, create an app integration:
   **Applications → Applications → Create App Integration → OIDC → Web
   Application**.
2. Set **Sign-in redirect URI** to `https://<base>/auth/callback`. Add a
   sign-out URI if you use one, though the app's logout is local.
3. Choose the authorization server. The default is
   `https://<org>.okta.com/oauth2/default`; a custom authorization server uses
   `https://<org>.okta.com/oauth2/<auth-server-id>`. Use that exact value as
   `issuer` so discovery resolves.
4. Grant the app to the users/groups who should sign in.
5. For group claims, open **Security → API → Authorization Servers → default
   (or yours) → Scopes & Claims**:
   - Add a `groups` scope if it is not present.
   - Add a claim named `groups`, include it in the ID token, value type
     `Groups`, filter `Matches regex` `.*` (or `StartsWith`
     `graphcraft-` when you only want platform groups).
6. Copy the client id into `platform.json`; store the client secret as
   `OKTA_CLIENT_SECRET` in the Kubernetes Secret.
7. Set `admin_group` and `editor_group` to the exact Okta group names that
   appear in the `groups` claim.

Provider entry:

```json
{
  "id": "okta",
  "label": "Okta",
  "kind": "okta",
  "issuer": "https://example.okta.com/oauth2/default",
  "client_id": "0oa...",
  "client_secret_env": "OKTA_CLIENT_SECRET",
  "scopes": ["openid", "profile", "email", "groups"],
  "admin_group": "graphcraft-admins",
  "editor_group": "graphcraft-editors"
}
```

### Microsoft Entra ID

1. **Entra admin center → App registrations → New registration.** Choose
   single tenant unless you intentionally support multiple tenants.
2. **Authentication → Add a platform → Web.** Add redirect URI
   `https://<base>/auth/callback`.
3. **Certificates & secrets → Client secrets → New client secret.** Copy the
   value immediately into `AZURE_CLIENT_SECRET`.
4. **API permissions:** delegated Microsoft Graph `openid`, `profile`, `email`
   (and `User.Read` if the userinfo endpoint is used). Grant admin consent.
5. **Token configuration → Add groups claim.** Select the group types you need.
   Important details:
   - Entra emits **group object IDs** (GUIDs) by default, not display names.
     Set `admin_group`/`editor_group` to those GUIDs, or configure the claim to
     emit a name claim and use the emitted values consistently.
   - For users in more than ~200 groups, Entra emits an overage claim instead
     of the full list, and this app does not call Graph to expand it. Use
     **Groups assigned to the application** (which emits only assigned groups)
     or keep platform groups small and dedicated.
   - Alternatively, leave `admin_group`/`editor_group` unset and manage
     memberships manually; the bootstrap admin still gets admin.
6. Issuer: `https://login.microsoftonline.com/<tenant-id>/v2.0` (the tenant
   id, not the domain, is the safe form).
7. Provider `kind` is `azure`.

Provider entry:

```json
{
  "id": "entra",
  "label": "Microsoft",
  "kind": "azure",
  "issuer": "https://login.microsoftonline.com/<tenant-id>/v2.0",
  "client_id": "<application-client-id>",
  "client_secret_env": "AZURE_CLIENT_SECRET",
  "scopes": ["openid", "profile", "email"],
  "admin_group": "<admin-group-object-id>",
  "editor_group": "<editor-group-object-id>"
}
```

Client secrets expire. Put the expiry in your rotation calendar, update the
Kubernetes Secret, and restart the Deployment before the old secret lapses.

### Google

1. In Google Cloud Console, configure the **OAuth consent screen**. Choose
   **Internal** for a Workspace-only deployment; External requires Google
   verification for broad use.
2. **APIs & Services → Credentials → Create credentials → OAuth client ID →
   Web application.**
3. Add **Authorized redirect URI** `https://<base>/auth/callback`.
4. Store the client secret as `GOOGLE_CLIENT_SECRET`; put the client id in
   `platform.json`.
5. Issuer: `https://accounts.google.com`. Scopes: `openid profile email`.
   Provider `kind` is `google`.

Provider entry:

```json
{
  "id": "google",
  "label": "Google",
  "kind": "google",
  "issuer": "https://accounts.google.com",
  "client_id": "<client-id>.apps.googleusercontent.com",
  "client_secret_env": "GOOGLE_CLIENT_SECRET",
  "scopes": ["openid", "profile", "email"]
}
```

**Google group limitation:** Google's standard OIDC ID token and userinfo
response do not include Workspace group membership (that needs the Admin SDK
Directory API and domain-wide delegation). `admin_group`/`editor_group` are
therefore not usable out of the box for Google. Use the bootstrap admin plus
manual memberships, or place Google behind an IdP that emits groups (for
example, federate Google Workspace into Okta or Entra). Do not assume a
`groups` scope will populate the claim.

### Generic OIDC

Any compliant provider can use `kind: "oidc"`, with the issuer's discovery
document, `openid profile email` (plus `groups` if available), and a
`client_secret_env`. The same redirect URI and RS256 validation rules apply.
If the provider signs ID tokens with another algorithm, it is not supported by
the current auth engine.

### Bootstrap admin and first login

Set the same address in both places before the first login:

- `GRAPHCRAFT_ADMIN_EMAIL` (chart `auth.adminEmail`)
- `platform.json` → `auth.bootstrap_admin`

On a successful OIDC callback the app looks up or creates a membership:

1. If the email is the bootstrap admin, grant **admin** on the platform and
   default workspace.
2. Else, if the provider's `admin_group` is in the `groups` claim, grant
   **admin**.
3. Else, if `editor_group` is present, grant **editor**.
4. Else grant **viewer** on the default workspace.

Verify with `GET /api/auth/me` after login (it returns the user, visible
workspaces, active workspace and auth mode/providers) or through the admin
UI. If the bootstrap account does not get admin, compare the exact email
claim (case and aliases) with the configured value and inspect the pod logs
for the auth callback result — never paste tokens into tickets.

## Workspaces and RBAC

### Model

- A **workspace** is the isolation boundary for lake tables, pipelines,
  streams, reports, agent configuration, plugin secrets and audit logs. Each
  has an id and a display name.
- A **membership** maps a subject/email to a workspace and a role. Subjects
  come from the OIDC `sub`; email/name are display metadata.
- A user can belong to several workspaces. The `gc_workspace` cookie selects
  the active one; the switcher calls `POST /api/platform/select-workspace`.
- Cross-workspace requests are rejected unless the caller is a platform admin.
- `/api/auth/me`, `/api/auth/providers`, `/auth/login`, `/auth/callback` and
  `/api/health` are unauthenticated or session-establishing. Static assets are
  public. Everything else requires a session.
- Mutating requests are origin-checked. `OPTIONS` is allowed unauthenticated.

### Roles and capabilities

Roles, from most to least privileged:

| Role | Intended access |
| --- | --- |
| `admin` | Everything in the workspace plus platform administration: workspaces, members, plugins, audit, backups. |
| `editor` | Read and write workspace content (lake tables, pipelines, streams, reports, agent configuration) and use the agent. |
| `operator` | Read, plus run/flush/ingest and job creation. |
| `viewer` | Read-only access to workspace content. |

The authorization engine maps routes to capabilities rather than checking
roles directly:

| Capability | Route examples |
| --- | --- |
| `Read` | workspace listings, lake/table reads, reports, lineage |
| `Write` | lake/pipeline/stream/report mutations |
| `Run` | pipeline run, flush, ingest, job creation |
| `Agent` | agent chat and agent tools |
| `Admin` | `/api/platform/**` (except select-workspace and `/api/auth/me`) |

The exact role-to-capability matrix lives in `graphcraft-auth`; the table above
describes the intended progression and the API surface. Treat admin as
platform-wide, not merely workspace-wide.

### Managing members

Admins can use the admin UI or the API:

```bash
# List memberships
curl -fsS -b cookies.txt https://graphcraft.example.com/api/platform/members

# Add or update a membership
curl -fsS -b cookies.txt -X POST \
  -H 'content-type: application/json' \
  -d '{"subject":"sub-from-idp","email":"analyst@example.com","name":"Analyst","workspace":"default","role":"editor"}' \
  https://graphcraft.example.com/api/platform/members

# Remove
curl -fsS -b cookies.txt -X DELETE \
  https://graphcraft.example.com/api/platform/members/<subject>/default
```

Every mutating request and auth event appends to
`workspaces/<id>/audit.jsonl` with time, actor, email, workspace, method,
path, status and action. The audit endpoint is admin-only and returns the most
recent entries.

Workspace creation/deletion is admin-only. Deleting a workspace removes it
from platform state; take a backup first if the data matters (the admin backup
endpoint copies a workspace into `/data/backups`).

## Plugins and trusted code

Plugins are installed under `/data/plugins/<plugin-id>` and are executed as
child processes by the Studio process. A plugin can be a connector, a tool or
a visual metadata provider. The host speaks newline-delimited JSON-RPC 2.0
over stdin/stdout and starts the entrypoint once per call, with a timeout.

**Security position:** plugins are trusted local code today, not a sandbox.

- A plugin runs with the same uid as Studio (10001), inside the same
  container, with the same filesystem and network access.
- It can read `/data`, including `platform.json`, every workspace and
  `secrets.json`; the declared `secrets:` capability controls what the host
  *passes* to it, not what the OS lets it read.
- Capabilities such as `lake.read`, `lake.write`, `network` and
  `secrets:<name>` are declared in the manifest and audited, but there is no
  kernel/container isolation per plugin yet.
- Plugins share the container's CPU/memory limits and can exfiltrate anything
  the container can reach, including cloud metadata endpoints and model API
  keys.

Rules for operators:

1. Install only code you or your team have reviewed. Say no to untrusted
   third-party plugin directories.
2. Keep the Studio namespace free of unrelated workloads and restrict egress
   with a NetworkPolicy where possible.
3. Do not run a multi-tenant or untrusted-user deployment on this backend.
   Plugins are an admin/agent feature for a trusted internal team.
4. Back up `/data/plugins` with the rest of `/data`; restore only code you
   still trust, because restoring a volume restores executable content.
5. The stock image includes Python 3 for Python plugins. If your plugin needs
   other runtimes or packages, build a derived image; the chart does not add
   runtimes.

The agent can scaffold, install and enable plugins when driven by an admin.
`plugin_guide` returns the manifest/protocol guide, `plugin_scaffold` writes a
starter plugin, and `plugin_install` copies a server-side directory into the
registry. Installation paths are on the Studio filesystem, not uploads from a
browser. Disable or remove a plugin from the Plugins admin page or
`POST /api/platform/plugins/{id}/enable`.

## Backup and restore

### What to back up

Back up the whole `/data` volume:

- `platform.json` (providers, workspaces, memberships)
- `jobs.json` (queue and job results)
- `workspaces/**` (warehouse, pipelines, streams, reports, agent config,
  plugin secrets, audit logs)
- `plugins/**` (executable plugin code and manifests)
- `backups/**` if you want to preserve admin-created copies

Also back up (separately, outside the volume):

- The Kubernetes Secret(s) referenced by `existingSecret`, or the external
  secret manager entries they come from.
- The chart values and image tag/digest used for the deployment.
- TLS certificates and Ingress configuration.

Sessions do not need backup; they are in memory.

### Consistent backup

The only consistent approach is to stop the writer or snapshot the volume at
the storage layer. Do not `kubectl cp` or `tar` a live `/data` while Studio is
running: JSON writes are atomic per file, but a multi-file copy can capture
`platform.json`, `jobs.json` and workspace files at different points in time.

#### Option A: CSI VolumeSnapshot (preferred)

```yaml
apiVersion: snapshot.storage.k8s.io/v1
kind: VolumeSnapshot
metadata:
  name: graphcraft-2026-12-06
  namespace: graphcraft
spec:
  volumeSnapshotClassName: csi-snapclass
  source:
    persistentVolumeClaimName: graphcraft
```

```bash
kubectl -n graphcraft apply -f volume-snapshot.yaml
kubectl -n graphcraft wait volumesnapshot/graphcraft-2026-12-06 \
  --for=jsonpath='{.status.readyToUse}'=true --timeout=10m
```

A snapshot is crash-consistent with respect to the filesystem. Take it during
a quiet period, or scale to zero first if you need an application-consistent
copy.

#### Option B: scale to zero and archive

```bash
kubectl -n graphcraft scale deployment/graphcraft --replicas=0
kubectl -n graphcraft wait --for=delete pod \
  -l app.kubernetes.io/name=graphcraft --timeout=5m
```

Then run a one-shot pod that mounts the same PVC plus a backup PVC and writes
a tarball. The `Recreate` strategy and RWO volume mean the backup pod can only
attach after the Studio pod is gone.

```yaml
apiVersion: v1
kind: Pod
metadata:
  name: graphcraft-backup
  namespace: graphcraft
spec:
  restartPolicy: Never
  securityContext:
    runAsUser: 10001
    runAsGroup: 10001
    fsGroup: 10001
  containers:
    - name: backup
      image: alpine:3.20
      command:
        - sh
        - -c
        - tar czf /backup/graphcraft-$(date +%Y%m%d-%H%M%S).tgz -C /data .
      volumeMounts:
        - name: data
          mountPath: /data
        - name: backup
          mountPath: /backup
  volumes:
    - name: data
      persistentVolumeClaim:
        claimName: graphcraft
    - name: backup
      persistentVolumeClaim:
        claimName: graphcraft-backup
```

Create `graphcraft-backup` first (RWO, sized for the archive), run the pod,
copy the tarball off-cluster, delete the pod, then scale Studio back to one:

```bash
kubectl -n graphcraft apply -f graphcraft-backup-pod.yaml
kubectl -n graphcraft logs -f graphcraft-backup
mkdir -p ./graphcraft-backup-2026-12-06
kubectl -n graphcraft cp graphcraft-backup:/backup ./graphcraft-backup-2026-12-06/
kubectl -n graphcraft delete pod graphcraft-backup
kubectl -n graphcraft scale deployment/graphcraft --replicas=1
```

The admin API `GET /api/platform/backup` makes a copy of a workspace inside
`/data/backups`. It is useful for workspace-level undo, but it is not a
disaster-recovery backup: it lives on the same volume and does not capture the
whole platform. Still copy it off-cluster.

### Restore

1. Scale the Deployment to zero and wait for the old pod to terminate.
2. Restore into the existing PVC (if it is intact) or provision a new PVC of
   at least the original size.
3. Attach a one-shot pod as above and extract the archive into `/data`.
4. Fix ownership if the restore created files under a different uid, for
   example `chown -R 10001:10001 /data` from a root helper pod. With a normal
   extraction by uid 10001 and a driver that honors `fsGroup`, this is not
   needed; hostPath and some CSI drivers ignore `fsGroup`.
5. Ensure the Kubernetes Secret with the same provider keys exists. The
   volume does not contain client secrets.
6. Scale to one replica and verify:
   - `GET /api/health` returns `{"ok":true}`,
   - login through each configured provider succeeds,
   - `platform.json` reports the expected workspaces/memberships,
   - jobs.json state is as expected (stale `Running` jobs are requeued),
   - plugin list and audit history are present.
7. Keep the old PVC until the restored instance has been validated.

Restoring older data into a newer binary is normally fine for
`platform.json` version 1, but back up before upgrades and test restores in a
non-production namespace. If you restore into a new release/PVC, point
`persistence.existingClaim` at the restored claim.

## Single-writer storage

The current backend is deliberately simple: JSON files, workspace directories
and an append-only audit log on a local filesystem. Atomic file replacement
prevents torn individual files, but it does not coordinate two writers.
Sessions and the job claim loop are in-process. Consequences:

- **One pod per volume.** Two pods on the same data would race on
  `platform.json`, `jobs.json`, audit appends and warehouse files. Lost updates
  and corrupt state are possible.
- **RWO, not RWX.** The chart uses a `ReadWriteOnce` PVC and `Recreate`.
  `RollingUpdate` can briefly run two pods or leave the new pod unable to
  attach the volume.
- **Restarts are safe.** On startup, stale `Running` jobs are requeued. There
  is a short outage while the pod restarts.
- **In-memory sessions.** A restart or move logs everyone out; there is no
  external session store yet.
- **Do not use an HPA.** The chart does not create one, and scaling the
  Deployment horizontally is unsupported while persistence is enabled.

The chart enforces the first rule at render time: with
`persistence.enabled=true`, `replicaCount` greater than 1 fails with a
message explaining the single-writer backend. `persistence.enabled=false`
(emptyDir) allows more replicas only because it is a disposable demo with no
shared state.

## Scaling path

Vertical scaling and multiple workspaces on one process are the supported way
to grow today. For horizontal scale, the state layer must move out of the
local filesystem:

1. **Platform and membership state** → PostgreSQL (or another transactional
   store) instead of `platform.json`.
2. **Job queue** → PostgreSQL/Redis/SQS with atomic claim semantics and
   visibility timeouts instead of `jobs.json` and an in-process claimant.
3. **Audit log** → append-only database table or log pipeline instead of
   per-workspace `audit.jsonl`.
4. **Warehouse data** → S3-compatible object storage (or a shared lakehouse
   catalog) instead of local directories.
5. **Sessions** → shared encrypted store with rotation, so rolling updates do
   not log users out.
6. **Workers** → separate Deployment/leader election so HTTP replicas stay
   stateless.
7. **Plugins** → an isolated execution service (separate pod/namespace, no
   direct `/data` mount, explicit secret injection) rather than local child
   processes.

Only after those changes should you switch to multiple replicas, `RollingUpdate`
or an HPA, and use RWX/object storage where appropriate. The current chart is
intentionally not shaped for that: it fails fast instead of pretending a shared
RWO volume is safe.

Interim tactics:

- Scale the pod vertically (`resources.requests/limits`) before considering
  another replica.
- Split unrelated teams into separate releases/namespaces with their own PVCs,
  not into replicas of the same release.
- Keep large agent/plugin workloads within the container's memory limit and
  use job cancellation instead of parallel pods.

## Operations

### Health and metrics

- `GET /api/health` — unauthenticated, used by startup/readiness/liveness
  probes. A pod is ready only after the HTTP listener answers.
- `GET /metrics` — Prometheus text: uptime, requests by status class, queue
  depth, job counts, tables/streams/pipelines for the active workspace. Scrape
  it from inside the cluster; it is not a replacement for per-request audit.
- Admin audit — `GET /api/platform/audit?limit=200`, backed by
  `workspaces/<id>/audit.jsonl`.

### Ingress and timeouts

Route the whole host to the Service; the app owns `/`, `/auth/callback` and
the API. Do not rewrite paths. Agent and plugin calls can be slow, so raise
proxy read/send timeouts (the example uses 300s) and the body size limit if
users upload data through the UI. Keep TLS at the Ingress and set
`auth.cookieSecure=true`.

### Resource sizing

The process is mostly I/O-bound but agent/pipeline work and plugin subprocesses
share its memory. Start with 500m CPU / 1Gi memory requests and a 4Gi memory
limit for a small team; watch `/metrics` and container memory, then adjust.
Plugins are not separately limited, so a runaway plugin can consume the whole
container budget.

### Routine checks

```bash
kubectl -n graphcraft get deploy,pod,pvc,ingress
kubectl -n graphcraft rollout status deployment/graphcraft
kubectl -n graphcraft logs deployment/graphcraft --tail=200
curl -fsS https://graphcraft.example.com/api/health
```

Take a backup before upgrades, rotate IdP client secrets before expiry, review
plugin installs, and keep the PVC and Secret in the same disaster-recovery
plan.

## Known limitations

- Single writer, single replica; no HA.
- Sessions are in-memory; restarts log users out; no API tokens yet.
- Provider definitions require editing `platform.json` during a maintenance
  window; there is no provider CRUD API.
- Google Workspace groups are not available through standard OIDC claims, so
  automatic Google group mapping is not supported today.
- Entra group overage (>~200 groups) is not expanded via Graph; use assigned
  groups or manual memberships.
- Plugins are trusted local code with no sandbox or per-plugin resource limits.
- The stock image includes Python 3; plugins needing other runtimes or
  Python packages require a derived image.
- The chart does not create a NetworkPolicy, PDB, HPA or backup CronJob.
  Network egress restriction and scheduled snapshots are cluster-side
  responsibilities.
- `/metrics` reflects the active workspace; it is not a multi-tenant metrics
  store.

