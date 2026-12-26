# LLG — Quick Start

LLG routes only selected apps through a faster, low-latency WireGuard + UDPspeeder tunnel. Everything else uses your normal internet.

![How LLG works](images/how-it-works.png)

## 1. Put these files in one folder

**Windows**
```text
LLG\
  llg-windows-x86_64.exe
  wireguard.conf
```

**Linux**
```text
LLG/
  llg-linux-x86_64
  wireguard.conf
```

`wireguard.conf` is your standard WireGuard client config (rename your `.conf` file to `wireguard.conf`). Keep it private: it contains your private key. That is the only extra file LLG needs next to the binary.

---

## 2. Windows

1. **Install WireGuard for Windows first** (one time): https://www.wireguard.com/install/  
   Do not import a tunnel manually; LLG creates and starts its own kernel tunnel.
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. **Double-click `llg-windows-x86_64.exe`**.  
   - First run sets everything up automatically.
   - Accept the **UAC** prompt (click **Yes**).
   - If Windows Firewall or simplewall asks, click **Allow**.
4. Throne opens. Do these **4 steps**:

![Throne dark theme — start in 4 steps](images/throne-dark.png)

   1. Tick **Tun mode** (it must show a checkmark).
   2. Pick a **Server** tab (default: **Server T1**; T0–T7 all work).
   3. Pick a **Cx-Sy** row (default: **C0-S1**).
   4. Click **Start**.

5. Open **CS2** or **Firefox**. That's it. Click **Stop** or close Throne to stop LLG.

> **Which tier should I choose?**  
> Start with the default **C0-S1** (or **C0-S0** for the lightest setting).  
> Upload (`C`) and Download (`S`) are independent; see **How tiers work** below.

---

## 3. Linux

1. Install **Throne 1.4.6** first and close it if it is open.
2. Put `llg-linux-x86_64` and `wireguard.conf` in the same folder. Make it executable if needed:
   ```bash
   chmod +x llg-linux-x86_64
   ```
3. Run it:
   ```bash
   ./llg-linux-x86_64
   ```
   The first run configures Throne and starts it. (Or run `./llg-linux-x86_64 setup` once, then `./llg-linux-x86_64 run`.)
4. In Throne, do the same 4 steps: **Tun mode → Server tab → Cx-Sy row → Start**.

---

## 4. Which apps use LLG?

By default, LLG routes **CS2** and **Firefox**. All other apps go **Direct** (normal internet).

To add another game or app, open Throne → **Routing**, edit the **LLG** routing profile, and add a process-name rule for its `.exe` (Windows, for example `EscapeFromTarkov.exe`) pointing to **llg-wg (kernel backend)**.

**Quick test:** open Firefox and visit https://www.cloudflare.com/cdn-cgi/trace  
If it shows your VPS IP, LLG is working. A non-listed app will show your normal ISP IP.

---

## 5. How tiers work — Upload (C) and Download (S)

LLG uses **FEC (Forward Error Correction)** in `speederv2` to recover from packet loss without waiting for retransmission. Each profile name is **`Cx-Sy`**:

- **`Cx` = Upload tier (`C0..C7`)** — your PC → LLG VPS
- **`Sy` = Download tier (`S0..S7`)** — LLG VPS → your PC

The two directions are **independent**. For example, `C1-S5` means Upload `C1` and Download `S5`; in Throne that is the **Server T5** tab → row **C1-S5**. (Throne labels the tabs `Server T0..T7`; the `S` number in the row name is the Download tier.)

`speederv2 -f x:y` means: **send `y` recovery packets for every `x` original packets**. LLG uses `x = 1`, so `1:N` sends **N recovery packets per original packet** — `0` is off, higher `N` adds more protection and more bandwidth.

### Upload tiers — `C0..C7` (your PC → LLG VPS)

| Tier | FEC | Recovery packets per original | Total traffic | Best for |
|---|---|---:|---:|---|
| **C0** | `1:0` | 0 | 1× | Off — stable connection, lowest latency/bandwidth |
| **C1** | `1:1` | 1 | 2× | Light protection — mild upload loss |
| **C2** | `1:5` | 5 | 6× | Strong protection — noticeable upload loss |
| **C3** | `1:10` | 10 | 11× | Very strong — heavy loss, high bandwidth |
| **C4** | `1:20` | 20 | 21× | Extreme — severe loss only |
| **C5** | `1:50` | 50 | 51× | Extreme — severe loss only |
| **C6** | `1:100` | 100 | 101× | Maximum — extreme loss only |
| **C7** | `1:200` | 200 | 201× | Maximum — extreme loss only |

### Download tiers — `S0..S7` (LLG VPS → your PC)

| Tier | Throne tab | FEC | Recovery packets per original | Total traffic | Best for |
|---|---|---|---:|---:|---|
| **S0** | Server T0 | `1:0` | 0 | 1× | Off — stable connection, lowest latency/bandwidth |
| **S1** | Server T1 | `1:1` | 1 | 2× | Light protection — mild download loss |
| **S2** | Server T2 | `1:5` | 5 | 6× | Strong protection — noticeable download loss |
| **S3** | Server T3 | `1:10` | 10 | 11× | Very strong — heavy loss, high bandwidth |
| **S4** | Server T4 | `1:20` | 20 | 21× | Extreme — severe loss only |
| **S5** | Server T5 | `1:50` | 50 | 51× | Extreme — severe loss only |
| **S6** | Server T6 | `1:100` | 100 | 101× | Maximum — extreme loss only |
| **S7** | Server T7 | `1:200` | 200 | 201× | Maximum — extreme loss only |

**Simple rule of thumb:**

- **Stable connection:** use **C0-S0** (no FEC both ways; fastest, least bandwidth).
- **Default:** **C0-S1** — Upload off, Download light protection.
- **Actions not registering / upload feels delayed:** increase **Upload `C`** one step at a time.
- **Rubber-banding / lag spikes on download:** increase **Download `S`** one step at a time.
- **If both directions are bad:** try matching tiers, e.g. `C1-S1`, then `C2-S2`, then `C3-S3`.
- **Do not jump to high tiers unnecessarily:** FEC multiplies traffic (for example `C3`/`S3` = 11× traffic) and can congest your connection and make latency worse.

Examples:

| Profile (tab → row) | Upload | Download | Effect |
|---|---|---|---|
| `Server T0` → **C0-S0** | Off | Off | Fastest, no redundancy |
| `Server T1` → **C0-S1** | Off | Light | Default; download protected |
| `Server T0` → **C1-S0** | Light | Off | Upload protected |
| `Server T2` → **C0-S2** | Off | Strong | Only download is lossy |
| `Server T2` → **C2-S2** | Strong | Strong | Both directions lossy |

---

## 6. If something does not work

- **Throne does not open on Windows:** install WireGuard for Windows, run `llg-windows-x86_64.exe run` again, accept UAC, and check `%LOCALAPPDATA%\LLG\client\windows\run-throne-admin-error.log`.
- **Firewall / simplewall (Windows):** allow the extracted copies under `%LOCALAPPDATA%\LLG\`:
  - `llg.exe`
  - `client\windows\bin\speederv2.exe`
  - `client\windows\bin\sing-box.exe`
  - `client\windows\Throne\ThroneCore.exe`
- **Tun mode:** always start Throne through the LLG binary, and make sure **Tun mode** is ticked before clicking **Start**.
- **Changed your WireGuard config?** Close Throne, replace `wireguard.conf` next to the binary, then run:
  - Windows: `llg-windows-x86_64.exe setup` then `llg-windows-x86_64.exe run`
  - Linux: `./llg-linux-x86_64 setup` then `./llg-linux-x86_64 run`
- **Check paths and config:** run `llg-windows-x86_64.exe status` or `./llg-linux-x86_64 status`.
- **Clean reset:** delete `%LOCALAPPDATA%\LLG` (Windows) or `~/.local/share/llg` (Linux), then start the binary again. Your `wireguard.conf` next to the binary stays untouched.
