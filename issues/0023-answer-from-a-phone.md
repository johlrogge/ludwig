---
status: done
---

# Answer from a phone on the same network

Joakim, 2026-12-21, answering utsikt's question 93: "Can I direct ludwig from my phone on the same network?" Today the page listens only on 127.0.0.1, so no.

Opening it to the network as it is would let anyone on that network answer as the operator, approve merges and start sessions: the page has no login, because only Joakim's own machine reaches it. Every sandboxed session can reach the local network too.

Done when Joakim can use the page from his phone, and nothing else on the network can: for example a pairing code shown on the desktop page once per device, a device key kept as a cookie, and the server refusing every request without one; or reaching it over a private link such as an SSH tunnel or Tailscale instead. Sandboxes keep their filter against the host's addresses, so a session can't use this way in.

## Plan (2026-12-22, Joakim's message 246 and question 255: at ludwig.local, phone and other devices too)

- Two doors. 127.0.0.1:5839 stays as it is: plain HTTP, no login. A second listener on the network, port 5840, HTTPS only, exists only when `~/.config/ludwig/page.json` says so; read at start, like `repos.json`.
- On the network door: Host must be `ludwig.local:5840` or `<hostname>.local:5840` (no DNS rebinding); writes need that Origin and JSON; every request but the pairing page needs a device cookie, else 401.
- Pairing starts only on this machine ("Pair a device" on the local page, later `ludwig pair`): an 8-character code, used once, 5 minutes, dead after 5 wrong tries, in memory only, never in the view; a QR of `https://ludwig.local:5840/pair#<code>`.
- Device cookie: 32 random bytes, `__Host-`, Secure, HttpOnly, SameSite=Strict, 400 days, renewed on use. Only its hash is stored, as facts DevicePaired/DeviceRevoked. Devices are listed on the page and revoked from it; revoking closes that device's open streams.
- HTTPS from Ludwig's own CA, made on first start, name-constrained to ludwig.local and <hostname>.local, kept in `$XDG_DATA_HOME/ludwig/tls/` (mode 600); its certificate downloadable from the local page with its fingerprint, installed once per phone. Plain HTTP ruled out: anyone on the Wi-Fi can answer mDNS for the name first and get the cookie.
- The daemon publishes ludwig.local itself with `avahi-publish -a -R`, IPv4 of the default-route interface, republished when the address changes; a failure shows on the page.
- Sandboxes don't change: they can't reach the host's addresses or send multicast.
- By hand: `systemctl enable --now avahi-daemon`; if a firewall runs, allow tcp 5840 and udp 5353 from the LAN only; install the CA on each phone.

Slices: S1 the phone works at `https://<hostname>.local:5840/` (TLS, the door, pairing, cookie, devices, revoke). S2 ludwig.local published. S3 `ludwig pair` with a QR in the terminal, device names, last seen. Left out: away from home (Tailscale), which device answered, port 443.

Done (sweep 2026-12-26): S1 built (TLS, network door, pairing, devices, revoke). Publishing ludwig.local and `ludwig pair` come back if missed.
