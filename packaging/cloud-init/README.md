# Wayfinder node: cloud-init

`user-data.yaml` turns a fresh Ubuntu 26.04 Server card for a Raspberry Pi into a Wayfinder node
on first boot. Networking is left to DHCP (give the Pi a reservation on your router).

## How to use it

1. Write Ubuntu 26.04 Server for Raspberry Pi to the card.
2. Copy `user-data.yaml` to a place outside this repository and replace every `REPLACE_ME_*`
   value (table below). Never commit the filled copy: it holds secrets.
3. Check it: `cloud-init schema -c user-data.yaml --annotate` should print `Valid schema`.
4. Copy it to the card's boot partition as `user-data`, replacing the file that is there.
   Do not add a `network-config`.
5. Boot the Pi. The first boot takes several minutes (package upgrade, Consul, Wayfinder).
   Follow it with `sudo tail -f /var/log/cloud-init-output.log`.

## Values to fill

| Marker | What to put there |
| --- | --- |
| `REPLACE_ME_USER` | The administrator's user name. It must match a principal in your SSH certificates. Appears three times. |
| `REPLACE_ME_HOSTNAME` | Short host name, for example `dns-a` |
| `REPLACE_ME_FQDN` | Full host name, for example `dns-a.example.test`. Also the Wayfinder node name. |
| `REPLACE_ME_SSH_CA_PUBKEY` | The SSH user CA public key, one line (`ssh-ed25519 AAAA... ca`) |
| `REPLACE_ME_CONSUL_HCL` | Your existing Consul agent config, pasted as is and indented to the block |
| `REPLACE_ME_CONSUL_TOKEN` | The Consul ACL token Wayfinder uses (read/write on the `wayfinder/` prefix, session write) |
| `REPLACE_ME_UI_PASSWORD_HASH` | `wayfinder hash-password` output for the UI password (argon2id) |
| `REPLACE_ME_ACME_DOMAIN` | The shared certificate's name, for example `dns.example.test`. Same on every node. |
| `REPLACE_ME_ACME_EMAIL` | The ACME account email |
| `REPLACE_ME_CLOUDFLARE_TOKEN` | Cloudflare API token with DNS edit on the zone |
| `REPLACE_ME_GITHUB_REPO` | `owner/name` of the repository whose releases hold `wayfinder-linux-arm64` |

`WAYFINDER_VERSION` in `setup.sh` is `latest`. Set it to a tag (for example `v1.2.3`) to pin a
release.

## What first boot does

- Host name, time zone (`Etc/UTC`), package upgrade, `zsh`.
- The administrator: `sudo` group, `zsh`, no password. A sudoers drop-in
  (`/etc/sudoers.d/90-node-admin`) gives sudo without a password until you set one with
  `sudo passwd <user>`; then delete the drop-in. The `ubuntu` user is not created.
- SSH: certificate login only (`TrustedUserCAKeys`, `AuthorizedKeysFile none`), no passwords,
  no root, and post-quantum key exchange only (`mlkem768x25519-sha256`,
  `sntrup761x25519-sha512`). `sshd -t` checks the drop-in first; a rejected drop-in is removed
  and setup stops.
- Consul from HashiCorp's apt repository (this release's suite, or the newest one HashiCorp
  has), with your config as `/etc/consul.d/consul.hcl`.
- Wayfinder: the release binary and its `.sha256` are downloaded and checked (a mismatch stops
  setup), then installed with the systemd unit and `/etc/wayfinder/node.hcl`
  (mode 640, `root:wayfinder`). The node issues or receives the shared certificate through
  Consul; no certbot.
- systemd-resolved's stub listener is turned off so Wayfinder can bind port 53, and
  `/etc/resolv.conf` points at the network's DNS servers. The host does not resolve through its
  own Wayfinder.
- Last, whether setup ends well or not, `/boot/firmware/user-data` is replaced with an empty
  `#cloud-config`, so the card holds no secrets. It is not deleted: the NoCloud seed must stay so
  the next boot is the same instance (same host keys, no `ubuntu` user). cloud-init keeps its own
  root-only copy under `/var/lib/cloud/instance/`, which still holds the secrets. If setup
  failed, read `/var/log/cloud-init-output.log`, fix the cause, and run the steps by hand or
  write a new card.

## UDP receive buffer (sysctl)

Wayfinder asks for a 1 MiB receive buffer on its DNS UDP socket. Linux grants at most
`net.core.rmem_max`, which is 208 KB by default. The kernel charges each queued query for its
whole network driver buffer (2-4 KB on a Pi), so 208 KB holds only about 64 queries. When a
burst of queries arrives while Wayfinder is busy, the kernel drops the rest and counts them in
`RcvbufErrors` (`/proc/net/snmp`, the `Udp:` line). When the limit is too low, Wayfinder logs
`udp receive buffer smaller than asked; raise net.core.rmem_max` at start.

Raise the limit on each node:

```sh
printf 'net.core.rmem_max = 4194304\n' | sudo tee /etc/sysctl.d/90-wayfinder.conf
sudo sysctl --system
sudo systemctl restart wayfinder
```

Check it: the start-up warning is gone (`journalctl -u wayfinder -b`), and `RcvbufErrors` does not
go up under load. The cost is at most 1 MiB of kernel memory for the socket, used only while
queries are queued.

## Checks after first boot

- `ssh -v <user>@<host>` with a CA-signed key logs in, and the log shows
  `kex: algorithm: mlkem768x25519-sha256`.
- A plain key with no certificate is refused.
- `sudo -n true` works.
- `systemctl is-active consul wayfinder` prints `active` twice.
- `kdig +tls @<host> example.test` completes a TLS handshake with the issued certificate.
- `/boot/firmware/user-data` holds only `#cloud-config`.
- After one reboot, `id ubuntu` fails and the SSH host key fingerprint is the same as before.
