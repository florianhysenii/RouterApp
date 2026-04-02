# Router App (OpenWrt AX3600)

Rust starter app for Xiaomi AX3600 + OpenWrt:

- Auto DNS optimization (ad-blocking + speed policy)
- Auto Wi-Fi channel collision handling policy
- Automatic 24-hour log retention pruning (background scheduler)
- Admin login UI for protected optimization actions
- Network diagnostics (latency, packet loss, jitter)

## Local run

```bash
cd RouterApp/router-app
cargo run
```

Open `http://127.0.0.1:8080`.

Set an admin password before running:

```bash
export ROUTER_APP_ADMIN_PASSWORD="your-strong-password"
```

## Deploy to router

```bash
cd RouterApp/router-app
chmod +x scripts/deploy.sh
ROUTER_HOST=192.168.1.1 ROUTER_USER=root ./scripts/deploy.sh
```

The script uploads:

- Binary to `/usr/bin/router-app`
- Init script to `/etc/init.d/router-app`
- Static files to `/opt/router-app-static`

Then it enables and restarts the service.

## Auto deploy from GitHub push

This repo includes `.github/workflows/deploy-router.yml`, which deploys on push to `main`.

Add these GitHub repository secrets:

- `ROUTER_HOST` (example: `192.168.1.1`)
- `ROUTER_USER` (example: `root`)
- `ROUTER_SSH_PRIVATE_KEY` (private key that can SSH into router)
