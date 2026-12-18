CARGO ?= cargo
BUILD := build
TARGET := $(BUILD)/cargo
RUST_SOURCES := $(shell find rust waybar -type f \( -name '*.rs' -o -name Cargo.toml \))
ARTIFACTS := $(BUILD)/nagara $(BUILD)/borda.so.1 $(BUILD)/minimizadas.so.2

.PHONY: all test
all: $(ARTIFACTS)

$(ARTIFACTS) &: Cargo.toml Cargo.lock $(RUST_SOURCES)
	$(CARGO) build --workspace --release --locked --target-dir $(TARGET)
	install -m755 $(TARGET)/release/nagara $(BUILD)/nagara
	install -m755 $(TARGET)/release/libnagara_hover.so $(BUILD)/borda.so.1
	install -m755 $(TARGET)/release/libnagara_minimized.so $(BUILD)/minimizadas.so.2

test: all
	$(CARGO) test --workspace --release --locked --target-dir $(TARGET)
	PYTHONDONTWRITEBYTECODE=1 python -m unittest discover -s tests -v
