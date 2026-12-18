# Wayfinder

Wayfinder is a DNS server + service for home networks providing multi-node HA through Consul KV with support for:

- Local zones with split-horizon
- Overrides in `/etc/hosts` format
- Forward zones (for example `consul` or an internal TLD) with their own upstreams.
- Plain DNS (UDP, TCP), DoT, DoQ, DoH and DoH3
- One web UI on the same port as DoH. Zones, records, overrides, forwarding, history with
  restore, and node status.
- Small: built for a Raspberry Pi. Target idle memory is under 30 MB.

## How it works

Each node runs one Wayfinder process. All shared data is in Consul KV under a prefix (default
`wayfinder/`). Each node watches the prefix with a blocking query, keeps a local copy on disk,
and serves DNS from memory. If Consul stops, DNS continues on the last good data. Only editing
stops.

```
            +-------------------- Consul KV --------------------+
            |  zones/<zone>   overrides   shared.hcl   history/  |
            +-----------^-------------------------^-------------+
                        | watch + CAS write       |
                 +------+------+           +------+------+
                 |  node A     |           |  node B     |
                 |  wayfinder  |           |  wayfinder  |
                 +-------------+           +-------------+
                  DNS + DoT/DoQ/DoH/DoH3 + web UI on each node
```

## Ports

| Port | Protocol | Listener kind |
|---|---|---|
| 53 UDP and TCP | Plain DNS | `udp`, `tcp` |
| 853 TCP | DNS over TLS | `dot` |
| 853 UDP | DNS over QUIC | `doq` |
| 443 TCP | DNS over HTTPS and the web UI | `https` |
| 443 UDP | DNS over HTTP/3 | `doh3` |

DoH, the UI, the REST API and the metrics share TCP 443. Requests to `/dns-query` are DNS,
`/api/` is the REST API and `/metrics` is Prometheus text. All other paths are the UI. `/healthz`
answers `ok` without a login.

## Configuration

There are two kinds of config.

### `node.hcl` (local to each node, not synced)

See examples configuration


### `shared.hcl` (in Consul KV, edited in the UI)

Forward zones, default upstreams and cache settings. The UI writes this key. You do not need
to edit it by hand.

```hcl
forward "internal.example.test" {
  upstream {
    address  = "192.0.2.53:853"
    protocol = "tls"
    tls_name = "dns.example.test"
  }
}

forward "consul" {
  upstream {
    address = "127.0.0.1:8600"
  }
}

default {
  upstream {
    address  = "198.51.100.1:53"
    protocol = "udp"
  }
}

cache {
  max_ttl = 30
  size    = 4096
}
```

Upstream protocols: `udp`, `tcp`, `tls`.

### Consul KV layout

All keys are under the prefix.

| Key | Value |
|---|---|
| `zones/<zone>` | RFC 1035 zone file text |
| `overrides` | `/etc/hosts` format: `IP name [name...]` |
| `shared.hcl` | Shared settings (above) |
| `history/<key>/<unix-ms>` | Earlier versions of a key |
| `deleted/<zone>` | Tombstone for a deleted zone |
| `nodes/<name>` | Each node's heartbeat: last-seen state, metrics, API token last use |
| `tokens/<id>` | An API token: name, scopes and the SHA-256 hash of its secret |
| `tls/cert`, `tls/key` | The shared certificate chain and key (PEM), used by every node |
| `acme/account` | The ACME account credentials |
| `acme/lock` | Held by a Consul session while one node renews the certificate |
| `acme/backoff` | After a failed renewal: failure count and the earliest next attempt |
| `acme/issued` | Which node issued the current certificate, and when |

Wayfinder uses KV, check-and-set, transactions (including `check-session`), blocking queries,
and sessions with acquire/release. It needs Consul 2.x. The private key in `tls/key` and the
account in `acme/account` are protected by Consul ACLs.

### The shared certificate

One certificate serves DoT, DoQ, DoH, DoH3 and the UI on every node. It lives in Consul and each
node keeps the last good copy in `<data_dir>/tls/`. A node with an `acme` block in `node.hcl` can
issue and renew it through Let's Encrypt DNS-01 with a Cloudflare API token: it checks a few
seconds after start and then every 12 hours, and renews when less than a third of the lifetime
is left. A Consul session lock makes sure one node renews at a time. There is no certbot.

## REST API

Scripts and agents can change zones and overrides through `/api/v1` on the HTTPS port. Paths
and bodies follow Cloudflare's v4 API, so the shapes look familiar:

| Method | Path |
|---|---|
| GET, POST | `/api/v1/zones` |
| GET, PATCH | `/api/v1/zones/{zone}` (PATCH changes the SOA) |
| GET, POST | `/api/v1/zones/{zone}/dns_records` |
| GET, PATCH, PUT, DELETE | `/api/v1/zones/{zone}/dns_records/{id}` |
| POST | `/api/v1/zones/{zone}/dns_records/batch` |
| GET, POST | `/api/v1/overrides/dns_records` |
| GET, PATCH, PUT, DELETE | `/api/v1/overrides/dns_records/{id}` |
| POST | `/api/v1/overrides/dns_records/batch` |
| GET | `/api/v1/user/tokens/verify` |

`/api/openapi.json` describes every route. Every reply is
`{success, errors, messages, result, result_info}`.

- The zone id is the zone name, for example `/api/v1/zones/example.test/dns_records`.
- A record id is computed from the record's name, type and content. It changes when the record
  changes; an old id gives 404.
- A write that loses a race to another node is tried again up to 3 times. Send
  `If-Match: <modify_index>` to fail with 412 instead.
- Removing more than half of a zone needs `confirm_bulk`; emptying the overrides needs
  `confirm_empty`.

```sh
curl -H "Authorization: Bearer wf_..." -H "Content-Type: application/json" \
  -d '{"name": "agent.example.test", "content": "192.0.2.50"}' \
  https://dns.example.test/api/v1/overrides/dns_records
```

### API tokens

Mint tokens on the **API tokens** page of the UI. A token's secret is shown once; Consul keeps
only its hash, so every node accepts it. Each token has scopes: `overrides:read` or
`overrides:write`, and `zones:read` or `zones:write` for every zone or for a list of zones.
Write includes read. Only a token with write on every zone can create a zone. The page shows
when each token was last used on any node, and rotates or revokes it.

## Metrics

Prometheus text, no login, on the HTTPS port:

- `/metrics`: this node.
- `/metrics/cluster`: every node, each series with a `node` label. Other nodes' values come
  from their heartbeat in Consul (every 30 s).

Scrape one or the other, not both, or every series counts twice. Families include
`wayfinder_dns_queries_total`, `wayfinder_dns_query_duration_seconds`,
`wayfinder_dns_dropped_total`, `wayfinder_cache_lookups_total`,
`wayfinder_upstream_attempts_total`, `wayfinder_consul_up`, `wayfinder_sync_held_total` and
`wayfinder_tls_cert_expiry_timestamp_seconds`.

## Install

- New Raspberry Pi node: `packaging/cloud-init/` holds a cloud-init template for Ubuntu 26.04
  that installs the SSH CA, Consul and the latest Wayfinder release.
- By hand: `docs/deploy.md`.
- Releases: the "Create Release" workflow tags a version with semantic-release and attaches
  `wayfinder-linux-arm64`, its `.sha256` and `wayfinder.service`.

## Commands

```
wayfinder run [--config <node.hcl>]
wayfinder import --corefile <path> [--config <node.hcl>] [--apply]
wayfinder compare --a <addr> --b <addr> --names <file>
wayfinder hash-password
```

- `run` starts the node. If a listener cannot bind or stops, the process exits with an error,
  so systemd restarts it.
- `import` reads a CoreDNS Corefile (`hosts`, `file`, and `forward` blocks) and its zone files.
  Without `--apply` it only prints what it found and every problem. With `--apply` it writes to
  Consul. It refuses to write if keys already exist. Run it once, on one node.
- `compare` asks two DNS servers the same questions (A, AAAA, CNAME, TXT, MX) for each name in
  the file, and prints the answers that differ. It exits 1 if any differ. Use it to check
  Wayfinder against the old server before cutover.
- `hash-password` reads a password from stdin and prints an argon2id hash for `node.hcl`:

  ```
  printf '%s' 'a long password' | wayfinder hash-password
  ```

## Build and test

Every build and test is a mise task. `mise tasks` lists them.

```
mise run preflight   # check pwsh, rustc, WSL distro, clang and ar
mise run check       # clippy, warnings are errors
mise run test        # integration tests; add a filter to run fewer
mise run e2e         # end-to-end tests
mise run build-pi    # static aarch64 binary, built in WSL
```

## License

See [LICENSE.md](LICENSE.md).
