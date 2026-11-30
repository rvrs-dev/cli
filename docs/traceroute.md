# rvrs traceroute

`rvrs traceroute <target>` traces the path to a target and groups the hops by network. Called as `traceroute`, or in a pipe, it prints what traceroute prints.

rvrs follows the Linux traceroute.

| Flag | Meaning | Default |
| --- | --- | --- |
| `-m`, `--max-hops <n>` | Last hop to probe, 1 to 255 | 30 |
| `-q`, `--queries <n>` | Probes per hop, 1 to 10 | 3 |
| `-w`, `--wait <s>` | Longest wait for a reply, in seconds | 5 |
| `-f`, `--first <n>` | First hop to probe | 1 |
| `-z`, `--sendwait <t>` | Pause between probes: seconds up to 10, milliseconds above | 5 ms |
| `-n` | Addresses only, no reverse DNS | |
| `-A`, `--as-path-lookups` | Each hop's AS number in the classic output | |
| `-4`, `-6` | Resolve the target to IPv4 or IPv6 | the system's order |
| `-I`, `--icmp` | ICMP echo probes | on |
| `-T`, `--tcp` | TCP probes to a port | |
| `-p`, `--port <n>` | The port for `-T` | 80 |
| `-t`, `--tos <tos>` | The TOS byte of the probes, decimal or `0x` hex. DSCP 46 (EF) is 184 | 0 |
| `-s`, `--source <address>` | Send from this address of this device | the system's route |
| `-i`, `--interface <name>` | Send through this interface | the system's route |
| `--mtu` | Find the path MTU once the trace is done | |
| `<packet length>` | Total packet size, after the target | 60 |

Where it differs from Linux traceroute:

- Probes are ICMP echo, or TCP with `-T`. Linux defaults to UDP. `-U` exits with an error that says so.
- All probes go out in parallel, so `-N` is accepted and does nothing.
- Once the destination answers, a probe still out waits ten times the slowest reply, at least 0.5 s and at most `-w`.
- A router that rate-limits ICMP replies may answer only the first probe of its hop. `-z 0.2` spaces the probes out.
- The classic output has traceroute's format (`host (address)  1.234 ms`, `* * *`, `!H`), but not byte for byte. Scripts should use `--json`.

Hops are grouped by network, as in the app. A hop that answers from an internet exchange's peering LAN (an IX, or IXP) is grouped under the exchange, `DE-CIX Frankfurt · IX`. `+2` after a hop's address says two more addresses answered there, and `--json` lists them under `responders`. When this device's address, or a hop before the first public one, is in shared address space (100.64.0.0/10), a sentence says it suggests carrier-grade NAT on this line. The classic output has none of these.

Exit codes: 0 when the run was made, whether or not the target answered. 1 when it couldn't be made, such as a name that didn't resolve. 2 for invalid arguments. 130 after a second Ctrl-C.

## A port: `-T -p`

```bash
rvrs traceroute -T -p 443 example.com
```

It answers two questions: what does the port do, and where does a SYN to it stop.

First rvrs connects to the port once. A SYN-ACK is an open port, a reset is a closed one, and no answer is a filtered one. Then it traces with TCP SYNs.

| The port is | The trace | The result says |
| --- | --- | --- |
| open | runs to the destination | `6 hops · 10.7 ms · port 443 open`, with the connect time and the MSS of the handshake |
| closed | runs to the destination | `port 81 closed`: the host answers and nothing listens |
| filtered | stops five silent hops past the last router that answered | `Port 81 filtered · no reply after 5 hops`, and which router answered last |

`--json` adds `probe` (`protocol`, `port`, `state`) to the report, and `connect` (ms) and `mss` (bytes) to `measured` for an open port. The MSS is what the two ends agreed on. Add 40 bytes for IPv4 or 60 for IPv6 to read it as a packet size, and a value under 1460 means something on the path, or the server, announced less than a 1500-byte MTU.

It needs no root. At most six SYNs are on the wire at once, and every connection that opens is reset at once. Where it differs from `traceroute -T`: rvrs completes the handshake before it resets, since an unprivileged process can't send a bare SYN, so the destination sees short connections.

The iOS app has no TCP probes.

## The path MTU: `--mtu`

```bash
rvrs traceroute --mtu example.com
```

After the trace, rvrs sends pings that may not be fragmented, starting at this device's own MTU, and reports the largest that crosses.

| Finding | Means |
| --- | --- |
| `full` | A packet as large as this device's MTU crossed, so 1500 on Ethernet |
| `limited` | A router answered that packets must be smaller and named the size. The result names that router and its hop. Path MTU discovery works on this path |
| `silent` | Small packets cross and larger ones get no answer from anyone. A router likely drops them without saying so, and connections hang once they send full-size packets. rvrs finds the edge to the byte |
| `unknown` | The target answered no ping of any size |

`--json` adds `mtu` (`bytes`, `finding`, `limitedBy`, `tried`) to the report and `path mtu` to `measured`. On a clean path it takes well under a second. A `silent` path takes up to twenty seconds, since every size that vanishes is tried twice.

It tests up to this device's own MTU and doesn't look for jumbo paths. It needs a target that answers ping. For one that doesn't, `-T -p <port>` reports the MSS of a TCP handshake. `--mtu` and `-T` work together. Linux traceroute's `--mtu` reports the MTU hop by hop; rvrs reports it for the path, with the router that limits it. The iOS app doesn't have it.
