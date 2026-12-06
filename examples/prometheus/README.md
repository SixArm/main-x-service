# Alert rules

[`mxi-alerts.yml`](mxi-alerts.yml) is a starting set of Prometheus alert
rules. Load it with `rule_files`, and name each scrape job `mxi-<service>`
with `metrics_path: /metrics.prom`. Routing and thresholds are the
deployment's to set. Check a change with `promtool check rules`.

| Alert | Where to look |
|---|---|
| `MxiOutbox*` | [event-bus outage runbook](../../agents/share/runbooks/event-bus-outage-replay.md) |
| `MxiLinkGraph*` | [reconciliation runbook](../../agents/share/runbooks/reconciliation-divergence.md) |

`MxiServerErrors` does not cover link-graph-service or patient-flow, which
do not count requests. `MxiLinkGraphReconcileStale`
assumes the default five-minute `LINK_GRAPH_RECONCILE_SECS`.
