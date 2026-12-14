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

DoH and the UI share TCP 443. Requests to `/dns-query` are DNS. All other paths are the UI.
`/healthz` answers `ok` without a login.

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
