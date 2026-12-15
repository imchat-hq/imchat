#!/usr/bin/env bash
set -euo pipefail
: "${EIM_TEST_DATABASE_URL:?use an isolated test database}"
cargo test --locked -p config-service --test instance_pg -- --ignored
cargo test --locked -p im-service --test ws_flow -- --include-ignored --test-threads=1
cargo test --locked -p task-service --lib pg_stable_pages_after_reconnect -- --ignored
cargo test --locked -p meet-service --lib pg_room_retry_after_restart -- --ignored
