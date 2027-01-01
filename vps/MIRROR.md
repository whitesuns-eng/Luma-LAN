# Independent update mirror

Use Python 3 and OpenSSL 3 on Linux. Run as an unprivileged user with write access to a dedicated public directory. Keep the relay keys and policy outside the web root.

    python3 mirror.py /srv/pepsa-public

Serve this directory over HTTPS. Example Caddy site (replace the hostname):

    updates.example.org {
        root * /srv/pepsa-public
        file_server
        header /version.json Cache-Control "no-cache"
    }

Run the script periodically, for example every 30 minutes from cron with flock to prevent overlapping runs. The script pulls the latest signed stable Windows EXE, detached signature and metadata from upstream. It verifies the pinned Ed25519 key and SHA-256 before switching version.json. Existing downloads continue to work if upstream is down. A preview is not distributed this way.

Set https://updates.example.org in Advanced → Обновления · зеркало и восстановление. Use the final HTTPS URL with no redirects, login or query string. Allow byte ranges for interrupted downloads. Clients reconstruct the file path on your server and still require the embedded publisher key. The server sees request IPs. The mirror cannot acquire a new release until upstream is reachable again.
