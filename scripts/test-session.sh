#!/usr/bin/env bash
set -euo pipefail
: "${EIM_TEST_REDIS_URL:?use an isolated disposable Redis}"
export EIM_SESSION_STRICT=1
EIM_REDIS_URL="$EIM_TEST_REDIS_URL" cargo test --locked -p auth-service --test api strict_two_issuers_rotate_once -- --ignored --exact
EIM_REDIS_URL="" cargo test --locked -p auth-service --test api strict_unavailable_issuer_returns_503 -- --ignored --exact
EIM_REDIS_URL="$EIM_TEST_REDIS_URL" EIM_QR_WEB_ORIGIN=https://qr.example.test \
  cargo test --locked -p auth-service --test api qr_login_strict_mobile_approval -- --ignored --exact
