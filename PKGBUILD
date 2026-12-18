pkgname=nagara
pkgver=0.2.0
pkgrel=1
pkgdesc='Interface Nagara para o compositor Umbriel'
arch=('x86_64' 'aarch64')
depends=('python' 'python-gobject' 'python-cairo' 'python-pillow' 'gtk3' 'gtk-layer-shell'
         'json-glib' 'umbriel' 'waybar' 'mako' 'libnotify' 'awww' 'wl-clipboard' 'cliphist'
         'wireplumber' 'libpulse' 'playerctl' 'networkmanager' 'curl' 'hicolor-icon-theme')
makedepends=('pkgconf' 'make' 'gcc' 'cargo')
optdepends=('fuzzel: seletor textual de paleta' 'kitty: terminal para atalhos de aplicativos'
            'flatpak: atalhos de aplicativos Flatpak' 'wine: atalhos de executáveis Windows'
            'bluez: controles de Bluetooth' 'pavucontrol: mixer da Waybar')
conflicts=('nagara-shell')
replaces=('nagara-shell')
options=('!debug')

build() {
    make -C "$startdir"
}

check() {
    make -C "$startdir" test
}

package() {
    local dest="$pkgdir/usr/share/nagara"
    install -Dm755 "$startdir/nagara" "$dest/nagara"
    install -Dm644 "$startdir/README.md" "$dest/README.md"
    for directory in payload defaults tools; do
        cp -r "$startdir/$directory" "$dest/"
    done
    install -Dm755 "$startdir/build/nagara" "$dest/build/nagara"
    install -Dm755 "$startdir/build/borda.so.1" "$dest/build/borda.so.1"
    install -Dm755 "$startdir/build/minimizadas.so.2" "$dest/build/minimizadas.so.2"
    install -d "$pkgdir/usr/bin"
    ln -s ../share/nagara/nagara "$pkgdir/usr/bin/nagara"
}
