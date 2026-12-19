# rvrs mtr

`rvrs mtr <target>` measures loss and latency at every hop, round after round, until Ctrl-C or `-c` rounds.

rvrs follows mtr.

```
$ rvrs mtr example.com
// mtr example.com  93.184.216.34 · IPv4 · this device

                                             Loss  Snt   Last    Avg   Best  Worst Jitter
      AS64500 Example Net · Frankfurt, DE
  1 │ 192.168.1.1                           16.7%   12    0.5    0.6    0.4    0.9    0.2  ▂▂▃▂▂▃▂▃××▂▂
  2 │ lo0.edge1.fra.example.net 198.51.100.1 0.0%   16    8.6   10.1    6.7   16.5    3.0  ▄▃▄▅▃▄▄▄▃▃▃▄▃▃▄▃
      AS64501 Example Edge
  3 ● 93.184.216.34                          0.0%   16   23.3   21.4   19.8   24.9    1.7  ▆▆▆▆▇▆▆▇▆▆▆▆▆▆▆▇

16 pkt · 0.0% loss · 21.4 ms avg · 3 hops · 2 networks · 16 s
● p50 20.7  ● p95 24.9  ● p99 24.9  ● loss 0.0%
min 19.8 · max 24.9 · jitter 1.7 ms
Stable. No loss over 16 packets. p95 24.9 ms, jitter 1.7 ms.
Hop 1 answers fewer probes than the hops after it. Routers often rate-limit these replies, so the
path itself is likely fine.
```

| Flag | Meaning | Default |
| --- | --- | --- |
| `-c`, `--report-cycles <n>` | Stop after n rounds | until Ctrl-C, or 10 for a report |
| `-r`, `--report` | Print mtr's report when the rounds are done | |
| `-w`, `--report-wide` | A report whose host column fits the longest name | |
| `-i`, `--interval <s>` | Seconds between rounds, from 0.1 | 1 |
| `-m`, `--max-ttl <n>` | Last hop to probe, 1 to 255 | 30 |
| `-f`, `--first-ttl <n>` | First hop to probe | 1 |
| `-s`, `--psize <bytes>` | Packet size, headers included | 64 |
| `-Z`, `--timeout <s>` | Seconds a probe may take before it counts as a loss | 2 |
| `-U`, `--max-unknown <n>` | Silent hops probed past the farthest that answered | 5 |
| `-n`, `--no-dns` | Addresses only, no reverse DNS | |
| `-b`, `--show-ips` | Names and addresses in the report | |
| `-z`, `--aslookup` | Each hop's AS number in the report | |
| `-4`, `-6` | Resolve the target to IPv4 or IPv6 | the system's order |
| `-j` | Prints the run as a report, as `--json` does | |
| `-T`, `--tcp` | TCP SYNs in place of ICMP echo | |
| `-P`, `--port <n>` | The port for `-T` | 80 |
| `-Q`, `--tos <tos>` | The TOS byte of the probes, decimal or `0x` hex. DSCP 46 (EF) is 184 | 0 |
| `-a`, `--address <address>` | Send from this address of this device | the system's route |
| `-I`, `--interface <name>` | Send through this interface | the system's route |

On a terminal the table updates in place and stays in the scrollback when the run ends. In a pipe, with `-r`, or called as `mtr`, rvrs prints mtr's report: a `Start:` line, the `HOST:` line with `Loss%   Snt   Last   Avg  Best  Wrst StDev`, and a line per hop.

What rvrs adds to what was measured:

- **Loss is red only when it reaches the end of the path.** A middle hop that drops replies while later hops are clean is likely rate-limiting them. rvrs shows that loss in gray and names the hop under the table. It needs two losses and 10% at a hop before it says so.
- **A verdict on the destination** after 10 packets, with the thresholds the app uses.
- **A strip of each hop's newest rounds** on a wide terminal: the height is the latency, a cross is a loss.
- **Every address that answered at a hop.** `+2` after a hop's address says two more answered there. `--json` lists them under `responders`, the busiest first, with their replies.
- **Responder changes.** When another address answers at a hop 5 times in a row while the hop wasn't balancing between addresses, the hop gets a yellow `↺` and a line under the table: "Hop 6 changed responder at round 140, from 198.51.100.1 to 198.51.100.9." A route change can cause it, and so can a balancing router, and probes without a fixed flow can't tell them apart. `--json` carries each change under `changes`. The rule is written down in `schema/README.md`.
- **Internet exchanges.** A hop that answers from an exchange's peering LAN is grouped under the exchange, `DE-CIX Frankfurt · IX`, apart from the networks around it. rvrs reads the list of exchanges and their prefixes from api.rvrs.dev once a day, which takes it from PeeringDB, and matches addresses on this device.
- **Carrier-grade NAT.** When this device's address, or a hop before the first public one, is in shared address space (100.64.0.0/10), a sentence says it suggests carrier-grade NAT on this line.

Differences from the original:

- MTR sends ICMP echo probes, or TCP SYNs with `-T`. `-u` returns an error.
- With `-T`, rvrs first connects to the port once, which says whether it is open, closed or filtered, and then sends SYNs with a TTL. Each SYN that reaches an open port is a connection the destination sets up, so rvrs resets it at once and keeps at most six probes on the wire, whatever hop they are for. A round takes longer than `-i` while silent hops hold them. No root is needed, and the summary ends with what the port did: `port 443 open`.
- An MTR over TCP beside one over ICMP tells a router that rate-limits ICMP replies from loss on the path: loss that carries to the destination in both is on the path.
- `rvrs mtr` never opens a full-screen view, so `-t` and `-g` return an error. `rvrs` on its own opens the terminal interface, and `mtr example.com` typed there runs an MTR.
- `-j` and `--json` print the rvrs report. mtr's own JSON, CSV and XML are not written.
- A long run keeps its newest 1200 rounds per hop.
- The first round probes every hop up to `-m` to find the path at once. After that rvrs stops `-U` hops past the farthest one that answered until the destination is known.
