# Wayfinder

Wayfinder is a DNS server for a small home network. It replaces CoreDNS and DNSProxy with one
static binary. It has a web UI to edit zones and overrides. It keeps two or more nodes in sync
through Consul KV.

- Local zones with split-horizon: if a zone has the record, Wayfinder answers it. If not, the
  query goes to the upstream.
- Overrides in `/etc/hosts` format. An override wins over every zone and upstream. Use
  `0.0.0.0` to block a name.
- Forward zones (for example `consul` or an internal TLD) with their own upstreams.
- Plain DNS (UDP, TCP), DoT, DoQ, DoH and DoH3, from one process and one certificate.
- One web UI on the same port as DoH. Zones, records, overrides, forwarding, history with
  restore, and node status.
- Small: built for a Raspberry Pi. Target idle memory is under 30 MB.

No DNSSEC. Wayfinder does not sign zones and does not pass DNSSEC records through.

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

Every save from the UI is a check-and-set write. If another save came first, the UI tells you
and nothing is overwritten. The old value goes to history (50 versions per key).

Sync has safety rules, so one bad write cannot empty a node:

- A value that does not parse is not applied. The node keeps the last good value.
- A deleted zone is removed only when the UI wrote a tombstone with it. Tombstones stay 30 days.
- A save that removes more than half of a zone's records is applied only after the UI asks
  "are you sure".
- An empty prefix, empty overrides, or a `shared.hcl` with no default upstream is not applied
  without a marker.

### Resolution order

For each query:

1. **Overrides.** An exact name match answers from the override. A type that the override does
   not have (for example AAAA for an IPv4 entry) gets an empty answer, so a blocked name cannot
   leak through IPv6.
2. **Local zones.** The longest zone that holds the name answers if it has records of the asked
   type, or a CNAME, for that name (exact or wildcard). A CNAME target is resolved through this
   same order. In all other cases the query falls through.
3. **Forward zones.** The longest matching forward zone sends the query to its upstreams.
4. **Default upstreams.**

## Ports

| Port | Protocol | Listener kind |
|---|---|---|
| 53 UDP and TCP | Plain DNS | `udp`, `tcp` |
| 853 TCP | DNS over TLS | `dot` |
| 853 UDP | DNS over QUIC | `doq` |
| 443 TCP | DNS over HTTPS and the web UI | `https` |
| 443 UDP | DNS over HTTP/3 | `doh3` |

DoH and the UI share TCP 443. Requests to `/dns-query` are DNS. All other paths are the UI.
`/healthz` answers `ok` without a login.

## Configuration

There are two kinds of config.

### `node.hcl` (local to each node, not synced)

Default path: `/etc/wayfinder/node.hcl`. See [examples/node.hcl](examples/node.hcl) for every
key.

```hcl
node_name = "node-a.example.test"
data_dir  = "/var/lib/wayfinder"

listener "udp"   { addr = "0.0.0.0:53" }
listener "tcp"   { addr = "0.0.0.0:53" }
listener "dot"   { addr = "0.0.0.0:853" }
listener "doq"   { addr = "0.0.0.0:853" }
listener "https" { addr = "0.0.0.0:443" }
listener "doh3"  { addr = "0.0.0.0:443" }

tls {
  cert = "/etc/wayfinder/tls/example.test.crt"
  key  = "/etc/wayfinder/tls/example.test.key"
}

auth {
  username      = "admin"
  password_hash = "<output of wayfinder hash-password>"
}

consul {
  address = "http://127.0.0.1:8500"
  token   = "<consul ACL token>"
  prefix  = "wayfinder/"
}

log {
  level     = "info"
  query_log = false
}
```

Unknown keys are an error. Wayfinder reloads the certificate files every 30 seconds, so a
renewed certificate needs no restart.

Use `0.0.0.0` for IPv4 listeners. A `[::]` wildcard is dual-stack on Linux and clashes with
`0.0.0.0` on the same port. To listen on IPv6, give a specific IPv6 address.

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
| `nodes/<name>` | Each node's last-seen state |

Wayfinder uses only KV, check-and-set, transactions and blocking queries. These work on Consul
1.5 and later.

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

## Build

Requires Rust 1.98 or later (edition 2024). All TLS uses the `ring` crypto provider. There is
no OpenSSL and no aws-lc-rs.

Native build (Windows, Linux, macOS):

```
cargo build --release
```

Raspberry Pi (aarch64, static musl binary), from Linux or WSL with `clang` and `ar` installed:

```
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl
```

[.cargo/config.toml](.cargo/config.toml) sets the linker (`rust-lld`) and the C compiler for
that target. The result is
`target/aarch64-unknown-linux-musl/release/wayfinder`, one static file of about 7 MB.

## Test

```
cargo clippy --all-targets -- -D warnings
cargo test -- --skip e2e_
cargo test e2e_
```

Tests use a fake Consul. To run the Consul tests against a real agent, set
`WAYFINDER_CONSUL_BIN` to the path of a `consul` binary.

## Deploy

See [docs/deploy.md](docs/deploy.md). In short:

1. Copy the binary to `/usr/local/bin/wayfinder` on each node.
2. Create the `wayfinder` user and `/etc/wayfinder`.
3. Put the certificate in place with a certbot deploy hook.
4. Write `node.hcl`.
5. Install [packaging/wayfinder.service](packaging/wayfinder.service) and start it.
6. Run `wayfinder import` once.
7. Cut over one node at a time: run on spare ports, compare, then move to the real ports.

To roll back, stop Wayfinder and start the old services again.

## License

See [LICENSE.md](LICENSE.md).
