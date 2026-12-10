pkgname=mihari
pkgver=1.0.7
pkgrel=1
pkgdesc="A small CPU, memory and swap monitor built with egui"
arch=('x86_64')
license=('MIT')
depends=('gcc-libs' 'glibc' 'hicolor-icon-theme' 'libx11' 'libxcb' 'libxkbcommon' 'noto-fonts-cjk' 'wayland')

_release_dir="target/release"

package() {
  install -Dm755 "${startdir}/${_release_dir}/${pkgname}" "${pkgdir}/usr/bin/${pkgname}"

  install -Dm644 "${startdir}/icons/128x128.png" \
    "${pkgdir}/usr/share/icons/hicolor/128x128/apps/${pkgname}.png"
}
