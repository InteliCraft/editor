# Marketplace API (plugins.intelicraft.dev)

The contract between the marketplace server (`InteliCraft/marketplace`), the
editor, the website (`https://intelicraft.dev`, `InteliCraft/website`) and
plugin CI (`InteliCraft/actions/publish`). All paths are under
`https://plugins.intelicraft.dev`. JSON bodies are UTF-8; errors are
`{"error": "<code>", "message": "<text for people>"}`.

Every endpoint is rate limited per client IP and answers
429 `rate_limited` with `Retry-After` (seconds) when a client asks too
often. An unknown path answers 404 `not_found`. `GET /healthz` answers
200 `ok` while the server runs.

## Index

### `GET /v1/index.json`

The plugin index, schema 2. The types are `plugin_manifest::index`
(`crates/plugin-manifest/src/index.rs`); readers ignore unknown fields and
refuse a `schema` newer than they know.

```json
{
  "schema": 2,
  "generated": "2026-12-29T12:00:00Z",
  "plugins": [{
    "id": "hello-toolwindow",
    "name": "Hello Tool Window",
    "description": "A sample.",
    "repo": "InteliCraft/hello-toolwindow",
    "homepage": null,
    "tags": ["sample"],
    "verified": true,
    "stars": 3,
    "installs": 41,
    "rating": {"average": 4.5, "count": 2},
    "updated": "2026-12-20T10:00:00Z",
    "readme": "# Hello…",
    "icon": null,
    "versions": [{
      "version": "0.2.2",
      "api": "0.3",
      "url": "https://github.com/InteliCraft/hello-toolwindow/releases/download/v0.2.2/hello-toolwindow-0.2.2.zip",
      "download_url": "https://plugins.intelicraft.dev/v1/download/hello-toolwindow/0.2.2",
      "sha256": "…64 hex…",
      "size": 123456,
      "installs": 12,
      "published": "2026-12-20T10:00:00Z",
      "prerelease": false,
      "capabilities": {"editor": "read", "process": false, "fs": [{"root": "data", "access": "read-write"}]},
      "grammars": [],
      "attested": true,
      "provenance": {
        "repo": "InteliCraft/hello-toolwindow",
        "workflow": "InteliCraft/hello-toolwindow/.github/workflows/release.yml@refs/tags/v0.2.2",
        "commit": "…40 hex…",
        "run_url": "https://github.com/InteliCraft/hello-toolwindow/actions/runs/123"
      }
    }]
  }]
}
```

- Versions are newest first. Yanked versions and hidden plugins are left
  out, and so are plugins without a version, plugins whose entry left the
  registry, and plugins whose repository the registry sync refused (see
  the registry webhook).
- `name`, `description`, `readme` and `icon` come from the newest version
  that is not a pre-release. `icon` is the text of the package's
  `icon.svg` (at most 64 KiB), not a URL. `homepage` falls back to the
  repository's page.
- `attested` is always `true`: nothing is published without a matching
  attestation. `provenance` is absent for a release an admin imported
  (`admin import-release`), since no CI run vouched for it.
- `rating` is absent when nobody has rated (readers also treat
  `"count": 0` as unrated); `average` is rounded to two decimals.
  `installs` counts deduplicated installs (see downloads); the counts in
  the index are at most a minute behind. Schema 1 named the plugin count
  `downloads`; readers accept both.
- `capabilities.process` is `true` whenever `process_rules` is non-empty, so
  schema-1 readers still see that the plugin runs processes.
- Sent with a strong `ETag` and `Cache-Control: public, max-age=60`; answers
  `If-None-Match` with 304. The ETag (and `generated`) changes only when
  the plugins do.

### `GET /v1/index.json.sig`

A detached Ed25519 signature over the exact bytes `GET /v1/index.json`
returned (same ETag). The body is one line:

```text
ed25519 <key-id> <base64 signature>
```

`<key-id>` is the first 16 hex digits of the SHA-256 of the 32-byte public
key. The editor pins the public keys it trusts (several, for rotation) and
requires a valid signature from one of them for the default index URL.

- The signature's URL is the index URL plus `.sig`; index URLs carry no
  query string.
- The server serves the index and its signature from one in-memory snapshot
  and swaps both at once, so a pair fetched back to back matches unless a
  publish lands in between. On a mismatch the editor fetches the pair once
  more.

## Downloads

### `GET /v1/download/<id>/<version>`

Counts an install and answers `302 Found` with `Location:` the version's
GitHub asset `url`. 404 `unknown_version` for an unknown or yanked version
and for a plugin that is not in the index. A client must still check the
SHA-256 from the signed index. The editor does not fall back to `url` when
this fails.

Counting: one install per (client IP, plugin, version, UTC day). The server
keeps only a hash of those with a random salt that lives in memory for the
day; IPs are never stored. A repeated download still redirects; it is just
not counted. The client IP is the one the reverse proxy in front of the
server reports (`X-Forwarded-For`).

## Publishing (plugin CI)

### `POST /v1/publish`

Called by `InteliCraft/actions/publish` after it attached the release asset.

- `Authorization: Bearer <GitHub Actions OIDC token>`, requested with
  audience `https://plugins.intelicraft.dev`.
- Body: `{"tag": "v0.2.2", "asset": "hello-toolwindow-0.2.2.zip"}`.
- The tag names the version: `v0.2.2`, `0.2.2` or `<prefix>-v0.2.2` (for a
  repository with several plugins). The asset must be named
  `<id>-<version>.zip`; in a repository with several registered plugins
  that name picks the plugin. The asset may be at most 64 MiB.

The server verifies the token (GitHub's JWKS, `iss`, `aud`, `exp`), finds the
registered plugin whose pinned GitHub `repository_id` equals the token's,
requires `ref == refs/tags/<tag>`, downloads the asset from that repository's
release, checks the manifest (id, version equals the tag's version,
supported API, valid capabilities) and requires a GitHub build-provenance
attestation for its SHA-256 made in the same repository.

The asset is fetched from its `browser_download_url`, following redirects
only to `github.com`, `objects.githubusercontent.com` and
`release-assets.githubusercontent.com`. The attestation check asks
`GET /repos/{repo}/attestations/sha256:{digest}` and needs a bundle whose
DSSE payload is an in-toto statement with that digest among its subjects,
the predicate type `https://slsa.dev/provenance/v1`, and
`predicate.buildDefinition.externalParameters.workflow.repository` equal to
`https://github.com/{repo}`. The server relies on GitHub having verified
the bundle's signature when it stored it. `provenance` in the index comes
from the token: `repository`, `job_workflow_ref`, `sha`, and the run URL
from `repository` and `run_id`.

| Status | `error` | Meaning |
| --- | --- | --- |
| 201 | | Published; body is the new `IndexVersion`. |
| 200 | | This exact asset (same SHA-256) was already published; body is its `IndexVersion`. |
| 400 | `bad_request` | Bad body, a tag that names no version, no such release or asset, a draft release, an asset over the size cap, or an invalid package or manifest (`message` says why). |
| 401 | `invalid_token` | Missing, invalid or expired token, or the wrong audience or issuer. |
| 403 | `not_registered` | The token's `repository_id` is not the pinned repository of a registered plugin, or the asset is named for a plugin of that repository that is not registered. |
| 403 | `wrong_ref` | The token's `ref` is not `refs/tags/<tag>`. |
| 409 | `version_exists` | The version exists with different content; releases are immutable. |
| 422 | `not_attested` | No matching build-provenance attestation. |
| 502 | `github_failed` | GitHub (its API, the token issuer's keys or the asset download) failed, or the asset is not on a GitHub release host; retry. |

### `POST /v1/yank`

Same authentication (any ref of the plugin's repository); body
`{"version": "0.2.2"}`, with `"id": "<plugin id>"` as well when the
repository holds several plugins. 204, idempotent; 404 `unknown_version`
when the plugin never had that version. A yanked version leaves the index
and its download answers 404.

### `POST /v1/hooks/registry`

The `InteliCraft/plugins` push webhook (`X-Hub-Signature-256`, HMAC with the
webhook secret). Re-reads `plugins/*.toml` and `owners.toml` at the pushed
commit. 204; 401 `bad_signature` on a bad signature. Only a `push` to the
registry's default branch syncs; other events (`ping`) and other branches
answer 204 and do nothing. The answer waits up to 8 seconds for the sync,
which otherwise finishes on its own.

The server also syncs when it starts and once a day, which refreshes every
repository's stars too. The first time an entry is seen, the numeric id of
its GitHub repository is pinned. A renamed or transferred repository keeps
its id and is followed. A repository that was deleted and created again
under the same name has another id: the entry is refused, the plugin
leaves the index and nothing can be published to it until the registry
names the original repository again.

## Accounts and ratings (the website)

The website owns GitHub sign-in, accounts and sessions; the marketplace
issues no sessions. The browser holds the website's cookie:

```text
__Secure-intelicraft_session=<opaque>; Domain=intelicraft.dev; Path=/; Secure; HttpOnly; SameSite=Lax
```

Since `Domain=intelicraft.dev`, the browser also sends it to
`plugins.intelicraft.dev`. The website's pages call the rating API with
`fetch(url, {credentials: "include"})`.

### Session check (marketplace → website)

For each request that needs a user, the marketplace sends

```http
GET https://intelicraft.dev/api/session
Cookie: __Secure-intelicraft_session=<value from the request>
Authorization: Bearer <WEBSITE_SESSION_SECRET>
```

forwarding only that cookie, with a 3-second timeout, no redirects and no
caching. The website answers:

| Website answer | Marketplace answers |
| --- | --- |
| 200 `{"id": "583231", "login": "octocat", "name": "The Octocat", "avatar_url": "https://avatars.githubusercontent.com/u/583231", "created_at": "2011-01-25T18:44:36Z"}` | The request goes on as that user. |
| 401, with any body or none (missing, expired or revoked session) | 401 `no_session` |
| Anything else: 403 (the service secret was refused), 5xx, a timeout, a redirect, a 200 whose body is not that shape | 503 `accounts_unavailable` |

`id` is the GitHub numeric user id as a decimal string; ratings are keyed by
it. `created_at` is when the GitHub account was created (ISO 8601). `name`
and `avatar_url` may be `null`. Identity never comes from anything else the
client sends: a request without the cookie is 401 `no_session` without the
website being asked. The marketplace never logs cookies or the secret.

### `GET /v1/me`

```json
{"id": "583231", "login": "octocat", "name": "The Octocat",
 "avatar_url": "https://avatars.githubusercontent.com/u/583231",
 "created_at": "2011-01-25T18:44:36Z",
 "ratings": {"hello-toolwindow": 5}}
```

### `PUT /v1/plugins/<id>/rating`

Body `{"stars": 1..5}`. 204; changing a rating replaces it. The index
carries the new average at once.

### `DELETE /v1/plugins/<id>/rating`

204, also when there was no rating. No body is needed, and one that is
sent is ignored; the `Content-Type: application/json` header is still
required (see CORS).

### `DELETE /v1/me`

Erases everything the marketplace holds for the user (their ratings) and
recomputes the plugins' aggregates. 204, also when there was nothing. The
website's backend calls it, with the user's cookie,
`Origin: https://intelicraft.dev` and `Content-Type: application/json`,
before it deletes the account and revokes its sessions. No body is needed,
and one that is sent is ignored.

### Errors for the rating API

| Status | `error` | When |
| --- | --- | --- |
| 400 | `bad_request` | Not JSON, or `stars` not an integer 1–5. |
| 401 | `no_session` | No cookie, or the website says the session is gone. |
| 403 | `account_too_new` | The GitHub account is younger than 30 days (`PUT` of a rating only; reading and deleting are not held back). |
| 403 | `bad_origin` | A write without the exact website `Origin` or without `Content-Type: application/json`. Checked first, before the session. |
| 404 | `unknown_plugin` | No such plugin (or it is not in the index). |
| 429 | `rate_limited` | Too many requests from the address, or too many writes by the user; `Retry-After` says when to retry. |
| 503 | `accounts_unavailable` | The website could not vouch for the session. |

### CORS

Only the configured website origin (`WEBSITE_ORIGIN`, production
`https://intelicraft.dev`) gets credentialed CORS:

```http
Access-Control-Allow-Origin: https://intelicraft.dev
Access-Control-Allow-Credentials: true
Access-Control-Allow-Methods: GET, PUT, DELETE
Access-Control-Allow-Headers: Content-Type
Vary: Origin
```

Preflights (`OPTIONS`) from that origin get 204 with those headers and
`Access-Control-Max-Age: 600`; other origins get 204 with no CORS headers.
Answers to the requests themselves, errors included, carry
`Access-Control-Allow-Origin`, `Access-Control-Allow-Credentials` and
`Vary: Origin`. Writes (`PUT`, `DELETE`) also need that exact `Origin`
(compared byte for byte) and the `Content-Type: application/json` header
(parameters such as `; charset=utf-8` are fine), else 403 `bad_origin`;
a `DELETE` needs the header but no body. The index and download endpoints
are public and send `Access-Control-Allow-Origin: *` without credentials.

## Server settings

Read at start from the environment (the NixOS module's `environmentFile`):

| Variable | Meaning |
| --- | --- |
| `WEBSITE_ORIGIN` | The website's origin, `https://intelicraft.dev`; the only CORS and write origin, and where `/api/session` lives. |
| `WEBSITE_SESSION_SECRET` | The service secret for `/api/session`, shared with the website. Never sent to browsers. |
| `REGISTRY_WEBHOOK_SECRET` | HMAC secret of the `InteliCraft/plugins` webhook. |
| `GITHUB_TOKEN` | Read-only token for the GitHub API (rate limits). Optional. |
| `SIGNING_KEY_FILE` | The Ed25519 key that signs the index, made with `intelicraft-marketplace keygen`. Without it, the systemd credential `signing-key` (`$CREDENTIALS_DIRECTORY/signing-key`) is used. |
| `PUBLIC_URL` | `https://plugins.intelicraft.dev`; the OIDC audience and the base of `download_url`. |
| `BIND` | The address to listen on; `127.0.0.1:8787` by default. |
| `DATABASE_URL` | The SQLite database, a path or `sqlite:<path>`. By default `marketplace.sqlite` in `STATE_DIRECTORY` (systemd sets it), else in the working directory. |
| `REGISTRY_REPO` | The registry repository; `InteliCraft/plugins` by default. |

For tests and local development only, `GITHUB_API_URL`, `OIDC_ISSUER`,
`OIDC_JWKS_URL` and `WEBSITE_API_URL` point the server at stand-ins for
GitHub's API (which may then serve release assets too), the token issuer,
its JWKS and the website's API. Never set them in production.
