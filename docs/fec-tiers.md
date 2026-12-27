# UDPspeeder FEC Tiers

LLG uses **FEC (Forward Error Correction)** in `speederv2` to recover from packet loss without waiting for retransmission. Each profile name is **`Cx-Sy`**:

- **`Cx` = Upload tier (`C0..C7`)** — your PC → LLG VPS
- **`Sy` = Download tier (`S0..S7`)** — LLG VPS → your PC

The two directions are **independent**. For example, `C1-S5` means Upload `C1` and Download `S5`; in Throne that is the **Server T5** tab → row **C1-S5**. (Throne labels the tabs `Server T0..T7`; the `S` number in the row name is the Download tier.)

On **Linux**, pick **Client (upload)** = `Cx` and **Server (download)** = `Ty` (where `Ty` corresponds to `Sy`) in LLG's **Routing tier** dropdowns. **Start Throne** opens Throne on that `Server Ty` tab / `Cx-Sy` profile and auto-starts it; the tables below still describe the FEC values. (On Windows, choose the tab/row manually in Throne.)

`speederv2 -f x:y` means: **send `y` recovery packets for every `x` original packets**. LLG uses `x = 1`, so `1:N` sends **N recovery packets per original packet** — `0` is off, higher `N` adds more protection and more bandwidth.

## Upload tiers — `C0..C7` (your PC → LLG VPS)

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

## Download tiers — `S0..S7` (LLG VPS → your PC)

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

## Simple rule of thumb

- **Stable connection:** use **C0-S0** (no FEC both ways; fastest, least bandwidth).
- **Default:** **C0-S1** — Upload off, Download light protection.
- **Actions not registering / upload feels delayed:** increase **Upload `C`** one step at a time.
- **Rubber-banding / lag spikes on download:** increase **Download `S`** one step at a time.
- **If both directions are bad:** try matching tiers, e.g. `C1-S1`, then `C2-S2`, then `C3-S3`.
- **Do not jump to high tiers unnecessarily:** FEC multiplies traffic (for example `C3`/`S3` = 11× traffic) and can congest your connection and make latency worse.

## Examples

| Profile (tab → row) | Upload | Download | Effect |
|---|---|---|---|
| `Server T0` → **C0-S0** | Off | Off | Fastest, no redundancy |
| `Server T1` → **C0-S1** | Off | Light | Default; download protected |
| `Server T0` → **C1-S0** | Light | Off | Upload protected |
| `Server T2` → **C0-S2** | Off | Strong | Only download is lossy |
| `Server T2` → **C2-S2** | Strong | Strong | Both directions lossy |
