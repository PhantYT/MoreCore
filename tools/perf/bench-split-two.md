# Two-run extraction microbenchmark

Run from the checkout (no dependencies, network, or Minecraft process):

    rustc --edition 2024 -O tools/perf/bench-split-two.rs -o /tmp/morecore-bench-split-two
    /tmp/morecore-bench-split-two

It compares the old two drains against the exact guarded candidate's extraction
primitive, even for shapes where the guard deliberately leaves the old path in
production. The report marks those shapes with guard=false. Fixed-size owned
payloads simulate copy sizes; they are not Player or a region tick. Seven
alternating old/new timing pairs cover short and long returns, appended groups,
dense selects and wider gaps. Input allocation/building, output destruction and
the real membership pass are outside the timed interval.

The candidate uses one short rotation followed by one drain, supported
by the workspace minimum Rust version. Timing is local and reports which
shapes were candidates for the guarded path. The prototype was not enabled in the server. Do not treat this as a player throughput, MSPT,
or production improvement claim; those require a separate controlled server workload.
