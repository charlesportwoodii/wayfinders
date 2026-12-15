# Wayfinder node config (local file, never synced). Shape:
#   node_name, data_dir            top-level attributes
#   listener "<kind>" { addr }     repeatable; kind = udp, tcp, dot, doq, doh3, https
#   acme { domains, email, directory, cloudflare { api_token } }
#                                  optional; issues the shared certificate through DNS-01
#   auth { username, password_hash }  required; argon2 hash
#   consul { address, token, prefix } optional; defaults http://127.0.0.1:8500, none, "wayfinder/"
#   log { level, query_log }       optional; defaults "info", false
# One listener per transport and port: on Linux a "[::]" wildcard is dual-stack and clashes with
# "0.0.0.0" on the same port. Wayfinder does not set IPV6_V6ONLY, so use 0.0.0.0 for IPv4, or
# list a specific IPv6 address (for example "[2001:db8::53]:53") next to it.
# Unknown keys or blocks are an error. data_dir defaults to /var/lib/wayfinder.

node_name = "node-a.example.test"
data_dir  = "/var/lib/wayfinder"

listener "udp" {
  addr = "0.0.0.0:53"
}

listener "tcp" {
  addr = "0.0.0.0:53"
}

listener "dot" {
  addr = "0.0.0.0:853"
}

listener "doq" {
  addr = "0.0.0.0:853"
}

listener "https" {
  addr = "0.0.0.0:443"
}

listener "doh3" {
  addr = "0.0.0.0:443"
}

# The certificate for DoT, DoQ, DoH3 and the UI is shared through Consul (tls/cert, tls/key) and
# kept in <data_dir>/tls/. A node with this block can issue and renew it; without it, the node
# only uses the shared one. directory defaults to Let's Encrypt production.
# acme {
#   domains   = ["dns.example.test"]
#   email     = "admin@example.test"
#   directory = "https://acme-v02.api.letsencrypt.org/directory"
#   cloudflare {
#     api_token = "REPLACE_ME_CLOUDFLARE_TOKEN"
#   }
# }

auth {
  username      = "admin"
  password_hash = "$argon2id$v=19$m=19456,t=2,p=1$ZXhhbXBsZXNhbHQ$ZXhhbXBsZWhhc2hleGFtcGxlaGFzaGV4YW1wbGU"
}

consul {
  address = "http://127.0.0.1:8500"
  token   = "00000000-0000-0000-0000-000000000000"
  prefix  = "wayfinder/"
}

log {
  level     = "info"
  query_log = false
}
