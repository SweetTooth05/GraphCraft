# Mock mode

GraphCraft Studio ships with an in-memory mock workspace so the embedded app can
be reviewed with **no server, no build step and no network**.

## When it is active

- Opening `index.html` over `file://` always starts in mock mode.
- `?mock=1` forces mock mode even when served by Studio.
- `?login=1` starts the mock signed out and shows the login screen. Sign-in
  and provider buttons are simulated locally; nothing is contacted.
- `?role=viewer|operator|editor|admin` overrides both mock workspace roles so
  the role gates can be reviewed (`viewer` hides agent and write actions).
- When served by Studio but a request fails at the network level (server not
  running, connection dropped) or `GET /api/state` returns 404 (the API is not
  present under this host), the app switches to mock and shows the **Mock data**
  chip in the status bar. Other 4xx/5xx JSON errors are treated as real API
  errors.

No request made by the app in mock mode leaves the machine. Provider endpoints
are never contacted.

## Seeded workspace

| Area | Contents |
|---|---|
| Lake | `sales` database with `sales` (3,617 rows), `product`, `territory`, `calendar`, `daily_revenue`, `live_orders`; `marketing` database with `campaigns` |
| Pipelines | `daily_revenue` (6 nodes, seeded run stats), `live_order_quality` (4 nodes), `commission_rollup` (draft) |
| Stream | `live_orders` targeting `sales.live_orders`, with a live in-memory WAL and a tail; a new synthetic event arrives every ~5 s |
| Report | `Contoso Sales` with two pages and 15 visuals; SVG is generated in the browser by `mockReportSvg()` |
| Agent | OpenAI and Ollama configs, all 12 provider presets, masked key placeholders |
| Auth | Local mode as **Local operator**; illustrative Okta and Google providers for the sign-in screen |
| Workspaces | `contoso` (admin) and `northwind` (editor), with separate roots under `~/graphcraft-workspace` |
| Members | Seven memberships across both workspaces with viewer/operator/editor/admin roles |
| Plugins | `sap-odata` (enabled connector), `snowflake-reader` (enabled connector) and `exec-briefing` (disabled visual) |
| Jobs | Queued, running, ok, error and cancelled job records in both workspaces |
| Audit | Twelve recent auth, workspace, pipeline, plugin and membership events |
| Lineage | Edges from sales, territory, live orders and campaigns into downstream tables |

State is held in memory for the lifetime of the page. Reloading resets the
workspace to this seed. Selections, SQL text and report page are reflected in the
hash so a refresh restores the current view where practical.

## Route coverage

| Method and path | Mock behaviour |
|---|---|
| `GET /api/state` | Full seeded workspace summary |
| `POST /api/lake/query` | Small SQL engine: `SELECT`, `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, `SHOW TABLES`, `DESCRIBE`, aggregates and common scalar functions |
| `GET/POST /api/lake/tables` | List / create Delta table with typed columns |
| `GET/DELETE /api/lake/tables/{db}/{t}` | Schema + rows, delete |
| `POST /api/lake/tables/{db}/{t}/rows` | `append` or `overwrite`; bumps version |
| `GET /api/lake/tables/{db}/{t}/csv` | CSV text |
| `GET/POST /api/streams`, `POST/GET /api/streams/{name}/events`, `POST .../flush`, `DELETE /api/streams/{name}` | Full stream lifecycle, WAL counters, micro-batch commit into the mock target table |
| `GET/POST /api/pipelines`, `GET/PUT/DELETE /api/pipelines/{id}` | Pipeline summaries and CRUD |
| `POST/PATCH/DELETE /api/pipelines/{id}/nodes[/{node}]` | Per-node create, edit name/config/x/y, delete |
| `POST /api/pipelines/{id}/run` | Topological mock execution with per-node rows in/out, ms and errors |
| `POST /api/pipelines/plan` | Deterministic natural-language plan; creates a real mock pipeline |
| `GET /api/report` | Two-page Contoso model and visual metadata |
| `GET/PUT /api/agent/config` | Masked config; accepted keys stay in memory only and are never returned |
| `POST /api/agent/test` | Simulated latency / connection result |
| `POST /api/agent/chat` + `GET /api/agent/jobs/{id}?after=N` | Scripted streaming job with thinking, tool calls, text deltas, usage and done |
| `GET /api/tools`, `POST /api/tools/{name}` | Sample tool catalog and a few grounded results |
| `GET /api/auth/me` | Local operator, two workspaces, active workspace and local-mode providers; `401` while `?login=1` and signed out |
| `GET /api/auth/providers` | Okta and Google provider metadata |
| `POST /auth/logout`, `POST /api/auth/mock-login` | Clear or restore the simulated session |
| `POST /api/platform/select-workspace` | Switches the active workspace and returns the auth payload; `GET /api/state` then reports the workspace root |
| `GET/POST /api/platform/workspaces`, `DELETE /api/platform/workspaces/{id}` | Workspace list and basic create/delete |
| `GET/POST /api/platform/members`, `DELETE /api/platform/members/{subject}/{workspace}` | Membership list, upsert and removal |
| `GET /api/platform/plugins`, `POST /api/platform/plugins/install`, `POST /api/platform/plugins/scaffold`, `POST /api/platform/plugins/{id}/enable`, `DELETE /api/platform/plugins/{id}`, `POST /api/platform/plugins/{id}/call` | Plugin registry, install from path, scaffold path, enable toggle, delete and simulated call |
| `GET /api/platform/audit?limit=200` | Reverse-chronological audit entries with actor, workspace, method, path, status and action |
| `GET /api/jobs?workspace=`, `GET /api/jobs/{id}`, `POST /api/jobs`, `POST /api/jobs/{id}/cancel` | Workspace job queue; new pipeline runs advance queued → running → ok in the mock |
| `GET /api/lineage` | Tables and pipeline edges for the Home lineage panel |

`/api/report.svg` and `/api/report/visual/{id}.svg` are not fetched in mock mode;
the UI uses the same generated SVG as a `data:` URL.

## What is simulated

- SQL runs against JavaScript row arrays, not Parquet files.
- Pipeline runs estimate transform row counts; the sink mutates the mock table
  counters but not its physical rows.
- Stream flush appends to the mock table; there is no disk WAL.
- The report SVG is a hand-built Power BI-style mock of the real `graphcraft-core`
  output; the agent's report tool mutates the mock visual list.
- Agent answers are deterministic scripts keyed by the prompt. They are designed
  to demonstrate streaming, collapsible thinking, tool cards and usage, not to be
  model output.
- Auth is a local in-memory session. Provider sign-in is simulated, the `next`
  hash route is not sent to an IdP, and no token or cookie is created. Workspace
  switching changes the displayed role and state root only.
- Plugins are metadata records. Enable, install, scaffold and delete mutate the
  in-memory registry; no process is spawned and no files are written.
- Jobs advance on timers while the page is open. A queued mock job becomes
  running after about 1.8 s and completes after another 1.6 s unless cancelled.

When a real Studio server is available, open the app through it:
`GET /` serves the app and `GET /assets/app.css|app.js` serve these files.
