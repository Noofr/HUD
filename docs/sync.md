# Sync between computers

To share sessions, permission requests, media controls, and UI settings across two or more machines, pair them.

With [Tailscale](https://tailscale.com) on both, open **Setup…**, **Another computer** on each, and paste the code of each into the other. By hand:

1. Set a unique `sync.machine` name and an identical non-empty `sync.key` on each machine.
2. Add each peer under `sync.peers` (`name`, `host`, optional `port` defaulting to `47822`, and optional `ssh` alias for remote session resume).
3. By default, the peer server listens on your Tailscale IP (detected via `100.64.0.0/10`) and only accepts loopback and Tailscale source addresses (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`).
4. To sync over a local LAN instead of Tailscale, set `sync.listen` (for example `"0.0.0.0"` or your LAN IP) and add your LAN subnet to `sync.allowed_cidrs` (for example `["192.168.1.0/24"]`).

Two things to know before you pair:

- **A pairing code works like a password.** It holds the shared key, so don't post it anywhere. Whoever has the key and can reach the port sees your sessions and can answer requests.
- **Tailscale encrypts what goes between the computers; a plain LAN doesn't.** There the key and everything shared can be read by others on the same network, so use step 4 only on a network you trust.

Every `sync` setting stands in [config.md](config.md).
