# OpenWrt AX3600 + Router App Guide

This guide sets up your Xiaomi AX3600 with OpenWrt, AdGuard Home, and the Rust `router-app` in this repo.

## 1) Flash OpenWrt safely (home checklist)

1. Confirm device model/revision is Xiaomi AX3600.
2. Download the exact OpenWrt image for AX3600 from official OpenWrt.
3. Backup current router config from stock firmware.
4. Keep one phone/laptop fully charged with downloaded recovery docs.
5. Flash using the method recommended for AX3600 on OpenWrt wiki.
6. After reboot, connect to router Wi-Fi/LAN and open `http://192.168.1.1`.

## 2) Base OpenWrt setup

SSH into router:

```bash
ssh root@192.168.1.1
```

Install core packages:

```bash
opkg update
opkg install ca-bundle ca-certificates curl jq \
  adguardhome uhttpd luci-ssl \
  iw iwinfo hostapd-common \
  zlib libgcc libstdcpp
```

Optional traffic stats package:

```bash
opkg install nlbwmon luci-app-nlbwmon
```

## 3) AdGuard Home setup (DNS + ads)

1. Start AdGuard:

```bash
/etc/init.d/adguardhome enable
/etc/init.d/adguardhome start
```

2. Open setup UI from phone/laptop on same Wi-Fi:
   - `http://192.168.1.1:3000`
3. During setup:
   - bind admin UI to `0.0.0.0:3000` (LAN only by firewall)
   - DNS listener on `0.0.0.0:53`
4. Set upstreams to DoH:
   - `https://cloudflare-dns.com/dns-query`
   - fallback `https://dns.quad9.net/dns-query`
5. In OpenWrt DHCP/DNS, point LAN clients to router DNS.

## 4) Build and deploy `router-app`

From your development machine (this repo):

```bash
cd RouterApp/router-app
rustup target add aarch64-unknown-linux-musl
chmod +x scripts/deploy.sh
ROUTER_HOST=192.168.1.1 ROUTER_USER=root ./scripts/deploy.sh
```

Verify:

```bash
ssh root@192.168.1.1 "/etc/init.d/router-app status || logread -e router-app"
```

Open app UI:

- `http://192.168.1.1:8080`

## 5) Wi-Fi-only access (no Ethernet needed)

Allow access from LAN zone (Wi-Fi is usually LAN zone by default):

```bash
uci add firewall rule
uci set firewall.@rule[-1].name='Allow-RouterApp-LAN'
uci set firewall.@rule[-1].src='lan'
uci set firewall.@rule[-1].proto='tcp'
uci set firewall.@rule[-1].dest_port='8080'
uci set firewall.@rule[-1].target='ACCEPT'
uci commit firewall
/etc/init.d/firewall restart
```

Do not allow this from `wan`.

## 6) 24-hour logs retention

`router-app` exposes `POST /api/retention/prune`. Run hourly via cron:

```bash
cat <<'EOF' >> /etc/crontabs/root
0 * * * * wget -qO- http://127.0.0.1:8080/api/retention/prune >/dev/null 2>&1
EOF
/etc/init.d/cron restart
```

## 7) Channel auto-rotation safety policy

Start with recommendation-only mode first:

- collect channel scans every 15 minutes
- switch only if score improves by threshold (e.g. >= 20%)
- cooldown between switches (e.g. 2 hours)
- avoid DFS channels unless explicitly enabled
- skip channel switches during high active-client count

This avoids frequent Wi-Fi drops.

## 8) Next implementation targets in code

1. Wire `set_dns_profile` to update AdGuard upstream via config/API.
2. Implement `iw` scan parser and scoring for 2.4 GHz + 5 GHz.
3. Add connected-clients endpoint from `ubus` + optional `nlbwmon`.
4. Add auth/session support before exposing advanced controls.
