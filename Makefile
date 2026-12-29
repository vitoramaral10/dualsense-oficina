# Instala só para o usuário atual. Para o sistema inteiro: make && sudo make install PREFIX=/usr/local
PREFIX ?= $(HOME)/.local
ID = io.github.vitoramaral10.DualSenseOficina

build:
	cargo build --release --locked

install:
	install -Dm755 target/release/dualsense-oficina $(DESTDIR)$(PREFIX)/bin/dualsense-oficina
	install -Dm644 data/$(ID).svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg
	install -Dm644 data/$(ID).desktop $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop
	sed -i 's|^Exec=.*|Exec=$(PREFIX)/bin/dualsense-oficina|' $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/dualsense-oficina
	rm -f $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(ID).svg
	rm -f $(DESTDIR)$(PREFIX)/share/applications/$(ID).desktop

.PHONY: build install uninstall
