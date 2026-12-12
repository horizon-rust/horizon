# Adaptive generation under exploration

[Issue #21836](https://github.com/horizon-rust/horizon/issues/21836) · [Measurements and method](../../benchmarks/server-adaptive-scheduling-2026-12-12.json)

The 25-explorer runs averaged 20 TPS by the benchmark's estimate on both builds. There was no consistent
tick-time improvement. At 35 explorers neither build sustained 20 TPS. I would keep the change experimental
until a larger trial shows a repeatable benefit.

## How scheduling changed

The dedicated server uses the clock's rolling 100-tick average, the configured tick duration and the time
left before the scheduled deadline. The last 10% of the tick budget gradually increases the reserve. When
the remaining time covers the average tick, the reserve is halved. Only decoration, finalization and lighting
jobs still outstanding after collecting results count against new work. A drained pool gets its full batch.

The existing limits are three generation, two decoration and four lighting jobs per worker, multiplied by
the time between updates in rounded 50 ms periods (one to eight). At most one generation slot per worker
per period is withheld. The nearest 5×5 around players and forced tickets retains access to the full batch.
The existing distance-sorted plan keeps unsent candidates. The change leaves the decoration dependency
order, completion processing, light snapshots, packet quotas and generation RNG intact. A pump that wakes
at the deadline leaves the result for the next tick. Paused, frozen, sprinting and pregenerating levels
use the original admission limit, as does the integrated server.

Two earlier versions were discarded. Counting newly submitted work against the same batch cut useful
delivery and increased waits. Raising the decoration cap to clear the backlog increased simulation cost
and missed the tick budget in both trial rounds.

## Measurements

Base `b3ecbe9ad3` and candidate `bbd0151cdd` ran consecutively in each round on one Blacksmith VM.
Release builds used CPUs 0–7 for Horizon and 8–15 for the bots, seven worker threads, fresh worlds,
seed 12345, view and simulation distances 10, creative mode and a join every 0.5 s. Both builds used
the same prepared 26.3 resources and temporary timing probe. The [December 7 run](server-benchmarks.md)
used different hardware. A previous box was cancelled before download. Its two partially recovered
25-explorer pairs went in opposite directions and are recorded separately in the JSON.

Tick times are averages of five-second query statistics. TPS below is the observed tick count per wall
second, which can exceed 20 during catch-up. The JSON also has the harness's capped TPS estimate. New/s
counts unique deliveries per recipient. Wait is milliseconds per bot per second spent without the bot's
current chunk, from the bot's 50 ms movement ticks. CPU is percent of a core. RSS is peak sampled MB.
Gen is mean/peak submitted generation awaiting collection. Queue is mean/peak pending worker jobs across
stages. Both are end-of-tick samples and can miss transient peaks.

### 25 full-speed explorers

60 s warm-up and 120 s measured. Flight speed was 22 blocks/s when terrain was available.

| Round | Build | Avg ms | P95 | P99 | TPS | New/s | Wait | CPU % | RSS | Gen | Queue |
|---:|:---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | base | 47.34 | 52.83 | 58.15 | 20.01 | 460.10 | 19.9 | 326.3 | 1655.3 | 20.76/21 | 0.01/18 |
| 1 | branch | 47.22 | 52.10 | 56.76 | 20.01 | 461.95 | 18.5 | 327.7 | 1659.8 | 20.78/21 | 0.01/14 |
| 2 | base | 47.19 | 52.06 | 56.94 | 20.01 | 459.89 | 20.3 | 325.7 | 1658.7 | 20.76/21 | 0.01/15 |
| 2 | branch | 48.18 | 57.48 | 65.37 | 20.02 | 443.49 | 25.5 | 325.1 | 1650.8 | 20.71/42 | 0.01/15 |
| 3 | base | 49.44 | 60.87 | 70.03 | 19.69 | 433.25 | 43.8 | 323.7 | 1638.9 | 20.47/42 | 0.01/16 |
| 3 | branch | 47.79 | 54.63 | 62.29 | 20.09 | 451.82 | 23.9 | 332.4 | 1636.5 | 20.60/42 | 0.01/17 |

### 25 mixed bots

25 s warm-up and 45 s measured. 60% walked, 20% explored at 4 blocks/s and 20% idled.

| Round | Build | Avg ms | P95 | P99 | TPS | New/s | Wait | CPU % | RSS | Gen | Queue |
|---:|:---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | base | 11.59 | 15.23 | 18.40 | 19.99 | 48.80 | 0.0 | 48.9 | 874.7 | 1.01/21 | 0.02/14 |
| 1 | branch | 9.81 | 13.67 | 17.16 | 20.01 | 48.80 | 0.0 | 44.0 | 875.9 | 1.03/21 | 0.02/14 |
| 2 | base | 9.11 | 13.40 | 16.80 | 19.99 | 48.40 | 0.0 | 41.7 | 873.6 | 1.04/21 | 0.02/14 |
| 2 | branch | 10.82 | 14.92 | 18.49 | 20.00 | 48.80 | 0.0 | 48.5 | 873.4 | 1.04/21 | 0.02/14 |

### 35 full-speed explorers

45 s warm-up and 75 s measured. Flight speed was 22 blocks/s when terrain was available.

| Round | Build | Avg ms | P95 | P99 | TPS | New/s | Wait | CPU % | RSS | Gen | Queue |
|---:|:---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | base | 49.13 | 53.74 | 57.07 | 20.01 | 429.75 | 122.1 | 317.1 | 1729.5 | 19.80/21 | 0.01/12 |
| 1 | branch | 48.69 | 52.97 | 58.06 | 19.96 | 451.32 | 98.7 | 324.9 | 1712.2 | 20.32/21 | 0.01/16 |
| 2 | base | 50.38 | 56.66 | 61.43 | 19.85 | 414.45 | 140.0 | 311.7 | 1707.5 | 19.41/21 | 0.00/7 |
| 2 | branch | 53.61 | 62.96 | 69.39 | 19.40 | 367.95 | 177.0 | 301.1 | 1693.2 | 18.83/42 | 0.01/16 |
| 3 | base | 56.14 | 64.32 | 71.39 | 18.05 | 326.59 | 247.4 | 301.1 | 1735.7 | 19.13/42 | 0.01/10 |
| 3 | branch | 54.29 | 60.92 | 66.84 | 18.69 | 350.01 | 203.1 | 299.7 | 1691.1 | 18.41/21 | 0.02/23 |

Round 2 exceeded the 10% equal-work tolerance on both total and unique delivery. Its slower branch
ticks came with fewer deliveries and longer waits. Treat that pair as an overload observation. Both
other pairs delivered more unique terrain on the branch.

### 1 walking bot

15 s warm-up and 30 s measured. This was a dedicated-server control. The integrated-server view-distance test ran separately.

| Round | Build | Avg ms | P95 | P99 | TPS | New/s | Wait | CPU % | RSS | Gen | Queue |
|---:|:---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | base | 4.02 | 5.37 | 6.70 | 20.00 | 2.10 | 0.0 | 16.1 | 568.3 | 0.28/21 | 0.14/14 |
| 1 | branch | 3.95 | 5.52 | 6.30 | 20.00 | 2.10 | 0.0 | 16.4 | 568.4 | 0.28/21 | 0.16/14 |
| 2 | base | 4.45 | 5.73 | 7.12 | 20.00 | 2.10 | 0.0 | 16.1 | 570.5 | 0.28/21 | 0.13/14 |
| 2 | branch | 3.97 | 5.00 | 6.25 | 20.00 | 2.10 | 0.0 | 16.9 | 573.4 | 0.28/21 | 0.14/15 |

## What took the time

At 25 explorers, mean tick time moved from 47.99 to 47.73 ms and mean P99 from 61.71 to 61.47 ms.
New deliveries went from 451.08 to 452.42/s and wait from 28.0 to 22.6 ms per bot per second.
Round 2 reversed those gains. At 35 explorers mean P99 rose from 63.30 to 64.76 ms while new
deliveries stayed near 390/s. Mixed and walking runs had no measured terrain waits.

At 25 explorers the mob and block spans together averaged 32.46 ms on base and 32.15 ms on the branch.
World update averaged 1.53 and 1.67 ms. Within that, scheduling generation took 0.056 and 0.065 ms,
collecting results 0.287 and 0.309 ms, and scheduling light 0.030 and 0.031 ms. LAN chunk delivery
took about 0.76 ms on both. Timings exclude the between-tick pump and worker CPU. The seven workers
used 1.90 and 1.95 cores in aggregate, with 0.095 and 0.101 runnable seconds waiting per wall second.
Queues usually drained by tick end. Reducing admission has little leverage in that regime. Natural
spawning, creature ticks and random block ticks are the larger targets for further profiling.
