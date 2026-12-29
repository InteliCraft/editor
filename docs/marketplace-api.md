# Marketplace API (plugins.intelicraft.dev)

The contract between the marketplace server (`InteliCraft/marketplace`), the
editor, the website (`https://intelicraft.dev`, `InteliCraft/website`) and
plugin CI (`InteliCraft/actions/publish`). All paths are under
`https://plugins.intelicraft.dev`. JSON bodies are UTF-8; errors are
`{"error": "<code>", "message": "<text for people>"}`.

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

- Versions are newest first. Yanked versions and hidden plugins are left out.
- `rating` is absent when nobody has rated (readers also treat
  `"count": 0` as unrated). `installs` counts deduplicated
  installs (see downloads). Schema 1 named the plugin count `downloads`;
  readers accept both.
- `capabilities.process` is `true` whenever `process_rules` is non-empty, so
  schema-1 readers still see that the plugin runs processes.
- Sent with a strong `ETag` and `Cache-Control: public, max-age=60`; answers
  `If-None-Match` with 304.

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
GitHub asset `url`. 404 for an unknown or yanked version. A client must
still check the SHA-256 from the signed index. The editor does not fall
back to `url` when this fails.

Counting: one install per (client IP, plugin, version, UTC day). The server
keeps only a hash of those with a random salt that lives in memory for the
day; IPs are never stored.

## Publishing (plugin CI)

### `POST /v1/publish`

Called by `InteliCraft/actions/publish` after it attached the release asset.

- `Authorization: Bearer <GitHub Actions OIDC token>`, requested with
  audience `https://plugins.intelicraft.dev`.
- Body: `{"tag": "v0.2.2", "asset": "hello-toolwindow-0.2.2.zip"}`.

The server verifies the token (GitHub's JWKS, `iss`, `aud`, `exp`), finds the
registered plugin whose pinned GitHub `repository_id` equals the token's,
requires `ref == refs/tags/<tag>`, downloads the asset from that repository's
release, checks the manifest (id, version equals the tag without `v`,
supported API, valid capabilities) and requires a GitHub build-provenance
attestation for its SHA-256 made in the same repository.

| Status | Meaning |
| --- | --- |
| 201 | Published; body is the new `IndexVersion`. |
| 200 | This exact asset (same SHA-256) was already published. |
| 400 | Bad body, or the package or manifest is invalid (`message` says why). |
| 401 | Missing, invalid or expired token, or the wrong audience. |
| 403 | The repository is not a registered plugin, or the ref is not the tag. |
| 409 | The version exists with different content; releases are immutable. |
| 422 | No matching build-provenance attestation. |
| 502 | GitHub failed; retry. |

### `POST /v1/yank`

Same authentication; body `{"version": "0.2.2"}`. 204, idempotent.

### `POST /v1/hooks/registry`

The `InteliCraft/plugins` push webhook (`X-Hub-Signature-256`, HMAC with the
webhook secret). Re-reads `plugins/*.toml` and `owners.toml` at the pushed
commit. 204; 401 on a bad signature.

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
| 401 `{"error": "no_session"}` (missing, expired or revoked session) | 401 `no_session` |
| 401 or 403 `{"error": "invalid_service_credentials"}` | 503 `accounts_unavailable` |
| Anything else: timeout, 5xx, a redirect, a body that is not the 200 shape | 503 `accounts_unavailable` |

`id` is the GitHub numeric user id as a decimal string; ratings are keyed by
it. `created_at` is when the GitHub account was created (ISO 8601). Identity
never comes from anything else the client sends. The marketplace never logs
cookies or the secret.

### `GET /v1/me`

```json
{"id": "583231", "login": "octocat", "name": "The Octocat",
 "avatar_url": "https://avatars.githubusercontent.com/u/583231",
 "created_at": "2011-01-25T18:44:36Z",
 "ratings": {"hello-toolwindow": 5}}
```

### `PUT /v1/plugins/<id>/rating`

Body `{"stars": 1..5}`. 204; changing a rating replaces it.

### `DELETE /v1/plugins/<id>/rating`

204, also when there was no rating.

### `DELETE /v1/me`

Erases everything the marketplace holds for the user (their ratings) and
recomputes the plugins' aggregates. 204, also when there was nothing. The
website's backend calls it, with the user's cookie and
`Origin: https://intelicraft.dev`, before it deletes the account and revokes
its sessions. Body `{}` with `Content-Type: application/json`.

### Errors for the rating API

| Status | `error` | When |
| --- | --- | --- |
| 400 | `bad_request` | Not JSON, or `stars` not an integer 1–5. |
| 401 | `no_session` | No cookie, or the website says the session is gone. |
| 403 | `account_too_new` | The GitHub account is younger than 30 days (writes only). |
| 403 | `bad_origin` | A write without the exact website `Origin` or without `Content-Type: application/json`. |
| 404 | `unknown_plugin` | No such plugin (or it is hidden). |
| 429 | `rate_limited` | Too many requests; `Retry-After` says when to retry. |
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

Preflights (`OPTIONS`) from that origin get 204 with those headers; other
origins get no CORS headers. Writes (`PUT`, `DELETE`) also need that exact
`Origin` and `Content-Type: application/json`, else 403 `bad_origin`. The
index and download endpoints are public and send
`Access-Control-Allow-Origin: *` without credentials.

## Server settings

Read at start from the environment (the NixOS module's `environmentFile`):

| Variable | Meaning |
| --- | --- |
| `WEBSITE_ORIGIN` | The website's origin, `https://intelicraft.dev`; the only CORS and write origin, and where `/api/session` lives. |
| `WEBSITE_SESSION_SECRET` | The service secret for `/api/session`, shared with the website. Never sent to browsers. |
| `REGISTRY_WEBHOOK_SECRET` | HMAC secret of the `InteliCraft/plugins` webhook. |
| `GITHUB_TOKEN` | Read-only token for the GitHub API (rate limits). |
| `SIGNING_KEY_FILE` | The Ed25519 key that signs the index. |
| `PUBLIC_URL` | `https://plugins.intelicraft.dev`; the OIDC audience and the base of `download_url`. |
