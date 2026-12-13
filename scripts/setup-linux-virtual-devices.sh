#!/usr/bin/env bash
set -euo pipefail

# Configura o elimina los dispositivos virtuales de CamCraft en Linux:
#   1) Cámara virtual: v4l2loopback (/dev/video10 -> "CamCraft Camera")
#   2) Micrófono virtual: PipeWire / PulseAudio ("CamCraft Mic")

VIDEO_NR="${CAMCRAFT_VIDEO_NR:-10}"
CARD_LABEL="CamCraft Camera"
SINK_NAME="camcraft_sink"
SOURCE_NAME="camcraft_mic"

usage() {
    echo "Uso: $0 [setup|status|teardown]"
    echo ""
    echo "Comandos:"
    echo "  setup     Carga v4l2loopback (/dev/video${VIDEO_NR}) y crea el micrófono virtual '${SOURCE_NAME}'"
    echo "  status    Muestra el estado actual de la cámara y micrófono virtual"
    echo "  teardown  Elimina el micrófono virtual y descarga v4l2loopback"
}

find_camcraft_video_dev() {
    for sysdev in /sys/class/video4linux/video*; do
        [[ -e "$sysdev/name" ]] || continue
        local name
        name="$(cat "$sysdev/name")"
        if [[ "$name" == *"$CARD_LABEL"* ]]; then
            echo "/dev/$(basename "$sysdev")"
            return 0
        fi
    done
    return 1
}

setup_vcam() {
    local existing
    if existing="$(find_camcraft_video_dev)"; then
        echo "[OK] Cámara virtual ya activa en ${existing} (${CARD_LABEL})"
        return 0
    fi

    echo "[INFO] Cargando módulo v4l2loopback en /dev/video${VIDEO_NR}..."
    if ! sudo modprobe v4l2loopback \
        video_nr="${VIDEO_NR}" \
        card_label="${CARD_LABEL}" \
        exclusive_caps=1; then
        echo "[ERROR] No se pudo cargar v4l2loopback. Instálalo en tu distribución (ej. v4l2loopback-dkms)." >&2
        return 1
    fi
    echo "[OK] Cámara virtual creada en /dev/video${VIDEO_NR} (${CARD_LABEL})"
}

setup_vmic() {
    if ! command -v pactl >/dev/null 2>&1; then
        echo "[WARN] 'pactl' no encontrado (instala pipewire-pulse o pulseaudio-utils para el micrófono virtual)." >&2
        return 0
    fi

    if pactl list short sinks | grep -q "${SINK_NAME}"; then
        echo "[OK] Bus de audio '${SINK_NAME}' ya existe"
    else
        pactl load-module module-null-sink \
            sink_name="${SINK_NAME}" \
            sink_properties=device.description="CamCraft_Audio_Bus" >/dev/null
        echo "[OK] Bus de audio '${SINK_NAME}' creado"
    fi

    if pactl list short sources | grep -q "${SOURCE_NAME}"; then
        echo "[OK] Micrófono virtual '${SOURCE_NAME}' ya existe"
    else
        pactl load-module module-remap-source \
            master="${SINK_NAME}.monitor" \
            source_name="${SOURCE_NAME}" \
            source_properties=device.description="CamCraft_Mic" >/dev/null
        echo "[OK] Micrófono virtual 'CamCraft Mic' (${SOURCE_NAME}) creado"
    fi
}

status_all() {
    echo "=== Estado de Dispositivos Virtuales CamCraft ==="
    local vdev
    if vdev="$(find_camcraft_video_dev)"; then
        echo "Cámara virtual   : ACTIVA (${vdev} -> ${CARD_LABEL})"
    else
        echo "Cámara virtual   : NO ACTIVA"
    fi

    if command -v pactl >/dev/null 2>&1 && pactl list short sources | grep -q "${SOURCE_NAME}"; then
        echo "Micrófono virtual: ACTIVO (${SOURCE_NAME} -> CamCraft Mic)"
    else
        echo "Micrófono virtual: NO ACTIVO"
    fi
}

teardown_all() {
    if command -v pactl >/dev/null 2>&1; then
        echo "[INFO] Eliminando módulos de audio virtual de CamCraft..."
        pactl list short modules | awk '/camcraft_mic|camcraft_sink/ {print $1}' | tac | while read -r mod_id; do
            pactl unload-module "$mod_id" 2>/dev/null || true
        done
    fi

    if lsmod | grep -q "^v4l2loopback"; then
        echo "[INFO] Descargando v4l2loopback..."
        sudo modprobe -r v4l2loopback || echo "[WARN] v4l2loopback está en uso por otra aplicación."
    fi
    echo "[OK] Limpieza completada."
}

ACTION="${1:-setup}"
case "$ACTION" in
    setup)
        setup_vcam
        setup_vmic
        status_all
        ;;
    status)
        status_all
        ;;
    teardown)
        teardown_all
        ;;
    -h|--help|help)
        usage
        ;;
    *)
        usage
        exit 1
        ;;
esac
