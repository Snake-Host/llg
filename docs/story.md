# Why LLG Exists

I live in Oran, Algeria, and I play competitive games with friends all over the country. Almost every evening, around 8:00 PM, our internet starts to degrade, and by around 11:00 PM it is at its worst. During those hours we get heavy packet loss in games like CS2, Escape from Tarkov, PUBG, and other similar competitive titles. The result is a very bad gaming experience — delayed shots, rubber-banding, and fights that feel unwinnable even on a good PC and a decent connection.

I tried many options to fix it: routing my traffic through a plain VPN using WireGuard, and other gaming/boost apps like NoPing. After a lot of trials and errors, I concluded that the packet loss was coming from our ISP's nationwide network at those peak hours — it was not tied specifically to me, my setup, or the game servers.

After more research, I found that routing my PC's traffic through an external VPS outside the country, and applying UDPspeeder between my PC and that VPS, greatly improved the packet loss problem. The VPS also needs to be as close as possible to keep latency low.

That setup solved the problem for me, but it was fiddly to assemble and share. LLG packages it into one launcher: it sets up the WireGuard tunnel, the UDPspeeder FEC tiers, and per-app routing for only the selected games and apps, so my friends can use the same fix without rebuilding everything from scratch.

## What this means for you

If your evenings look like ours — the connection is fine during the day and falls apart during peak hours for everyone around you — LLG gives you a repeatable way to route just your games through a nearer, cleaner path. You bring a VPS and a WireGuard config; LLG handles the rest.

Important: LLG improves your Internet connection only when the problem is between you and your VPS (your PC/ISP path to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

Ready to try it? See the [Quick Start](quick-start.md), or learn [how it works](how-it-works.md).
