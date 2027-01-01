# Pepsa VPS 2.0.3 · Linux x86-64

One binary serves a private Iroh relay on loopback and an optional always-on room directory. It does not host your game. Use a recent Linux distribution with systemd. The binary is built on Ubuntu 24.04.

1. Point a DNS name at the VPS. Install Caddy, replace relay.example.org in Caddyfile with your domain and merge the block into your Caddy configuration. Enable HTTPS and WebSocket forwarding. Only the proxy needs public HTTP and HTTPS ports. Keep 3340 local.
2. Install pepsa-vps at /usr/local/bin/pepsa-vps (mode 0755), and pepsa-vps.service at /etc/systemd/system/pepsa-vps.service. Run systemctl daemon-reload. Start the unit once to provision its state directory. It stops until members.txt exists.
3. In the Windows app open Advanced, select the saved room and copy each player's public IDs into /var/lib/pepsa-vps/members.txt, one ID per line. Only list trusted participants. A blank list denies all players. The file must be readable by the service. Restart the service after edits.
4. For relay-only mode leave /etc/pepsa-vps.env absent. For an always-on directory create this root-owned file with mode 0600, setting PEPSA_ROOM, PEPSA_PASSWORD and PEPSA_OWNER to the exact room name and password on separate lines, e.g. PEPSA_ROOM="Night shift". Set PEPSA_OWNER to the 64-character device fingerprint copied by the owner from Advanced → Management for this room. This is separate from the relay IDs. The server persists access policy in policy.json after changes. Keep this file when restarting and protect it like the directory key. Use a long random password. The VPS operator must be trusted. The directory key survives restarts in directory.key. Active membership and temporary address reservations live in memory.
5. Run systemctl enable --now pepsa-vps, then systemctl restart pepsa-vps. Read the Directory ID using journalctl -u pepsa-vps. Check Caddy and the unit logs for errors.
6. All players should save the same HTTPS relay address under Advanced and reconnect. If using the permanent directory, also paste its public ID on every PC. Leave that field empty for peer election. No public fallback is used with a private relay. A pinned directory outage blocks new membership until the service returns. Existing peer links can continue if their transport remains available.

Back up directory.key privately. The allowlist contains public IDs only. Never copy passwords or the key into members.txt. Room and device changes can change IDs. Direct peer paths are still possible. Multiple configured lanes on one VPS share a failure domain.

Use 2.0.3 clients and regenerate members.txt for this version. Device identities are per saved room. Copy the fingerprint using the Windows management panel before switching to a pinned VPS directory.
