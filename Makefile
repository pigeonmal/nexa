# Canonical verification entry points. Choose the smallest target that
# covers the change; see AGENTS.md for the scope rules.

.PHONY: fmt clippy check docs test-fast test-full ios android verify

fmt:
	python3 scripts/cargo-safe.py fmt --check

clippy:
	python3 scripts/cargo-safe.py clippy --workspace --all-targets

check:
	python3 scripts/cargo-safe.py check --workspace --locked

docs:
	python3 scripts/cargo-safe.py test --locked -p nexa-cli -p nexa-ir --test dependency_cache --test plugin_reference --test project_config_reference --test language_reference --test system_icon_docs

test-fast:
	python3 scripts/test-workspace-parallel.py --tier fast

test-full:
	python3 scripts/test-workspace-parallel.py --tier full

ios:
	bash scripts/check-ios-portable.sh
	bash scripts/check-ios-updates.sh

android:
	bash scripts/check-android-portable-jvm.sh

verify: fmt clippy docs test-fast
