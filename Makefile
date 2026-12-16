CC ?= cc
CFLAGS ?= -O2
BUILD := build
PLUGINS := $(BUILD)/borda.so.1 $(BUILD)/minimizadas.so.2

.PHONY: all test
all: $(PLUGINS)

$(BUILD)/borda.so.1: payload/waybar/hover.c
	mkdir -p $(BUILD)
	$(CC) $(CPPFLAGS) $(CFLAGS) -shared -fPIC $(LDFLAGS) -o $@ $< $$(pkg-config --cflags --libs gtk+-3.0 gtk-layer-shell-0)

$(BUILD)/minimizadas.so.2: payload/waybar/minimizadas.c
	mkdir -p $(BUILD)
	$(CC) $(CPPFLAGS) $(CFLAGS) -shared -fPIC $(LDFLAGS) -o $@ $< $$(pkg-config --cflags --libs gtk+-3.0 gio-unix-2.0 json-glib-1.0)

test: all
	PYTHONDONTWRITEBYTECODE=1 python -m unittest discover -s tests -v
