#!/usr/bin/env bash
# Valida que el .deb de Quorb se instala y la app arranca en Ubuntu 22.04 limpia.
# Expone fallos típicos de bundle: deps de runtime que faltan en la imagen
# (libwebkit2gtk-4.1-0), scripting de postinst roto, binario que crashea al
# arrancar sin display real.
set -euo pipefail
ARTIFACTS_DIR="${ARTIFACTS_DIR:-/artifacts}"

echo
echo "=== [1/2] .deb ==="
# Tauri nombra el paquete «Quorb_<version>_amd64.deb» (Q mayúscula); el glob
# debe ser case-insensitive o no encuentra nada y el skip oculta la validación.
DEB="$(find "$ARTIFACTS_DIR" -maxdepth 1 -type f -iname '*.deb' 2>/dev/null | sort | head -1 || true)"
if [ -z "$DEB" ]; then
  echo "✖ No hay ningún .deb en $ARTIFACTS_DIR: se esperaba el bundle .deb y no se puede validar." >&2
  exit 1
fi
echo "Instalando $DEB ..."
dpkg -i "$DEB" || { echo "  dpkg -i falló; resolviendo deps con apt-get -f install..."; apt-get -f install -y; }

# Si el postinst requirió un segundo dpkg --configure, completámoslo.
dpkg --configure -a || true

echo "Comprobando la entrada .desktop del portal (app-id es.egdev.quorb)..."
# El bundler de Tauri 2.12 empaqueta un único .desktop derivado de productName
# (Quorb.desktop); postinst lo renombra al basename del app-id. El .deb debe
# traer exactamente una entrada y el sistema instalado sólo es.egdev.quorb.desktop.
PACKAGE_DESKTOPS="$(dpkg-deb -c "$DEB" | awk '{print $NF}' | grep -E '^\.?/?usr/share/applications/.*\.desktop$' || true)"
PACKAGE_DESKTOP_COUNT="$(printf '%s\n' "$PACKAGE_DESKTOPS" | grep -c . || true)"
if [ "$PACKAGE_DESKTOP_COUNT" -ne 1 ]; then
  echo "✖ El .deb debe contener un único .desktop en usr/share/applications (hay $PACKAGE_DESKTOP_COUNT: ${PACKAGE_DESKTOPS:-ninguno})." >&2
  exit 1
fi
DESKTOP="/usr/share/applications/es.egdev.quorb.desktop"
if [ ! -f "$DESKTOP" ]; then
  echo "✖ Falta $DESKTOP tras instalar el .deb: el portal no puede resolver el app-id." >&2
  exit 1
fi
if [ -e /usr/share/applications/Quorb.desktop ]; then
  echo "✖ También se instaló /usr/share/applications/Quorb.desktop: dos entradas de menú." >&2
  exit 1
fi
for pattern in '^\[Desktop Entry\]$' '^Type=Application$' '^Name=Quorb$' '^Exec=quorb$' '^Icon=quorb$'; do
  if ! grep -Eq "$pattern" "$DESKTOP"; then
    echo "✖ $DESKTOP no contiene la línea esperada: $pattern" >&2
    exit 1
  fi
done
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$DESKTOP"
fi

echo "Binario instalado: $(command -v quorb || ls /usr/bin/quorb* /opt/quorb* 2>/dev/null | head -1)"
if ! command -v quorb >/dev/null 2>&1; then
  echo "error: no hay 'quorb' en el PATH tras instalar el .deb" >&2
  exit 1
fi

LOG="$(mktemp)"
echo "Arranque headless (xvfb + dbus, timeout 60s)..."
set +e
timeout -k 10 60 dbus-run-session -- xvfb-run -a quorb >"$LOG" 2>&1
code=$?
set -e

if [ "$code" -eq 124 ]; then
  echo "✔ .deb OK: quorb siguió vivo a los 60s bajo X virtual (ventana creada)."
else
  echo "✖ .deb falló (código $code). Log:" >&2
  tail -40 "$LOG" >&2
  exit 1
fi