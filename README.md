# CamCraft

Convierte tu teléfono Android en una **cámara web y micrófono virtual de baja latencia** en Linux, conectado por **cable USB (ADB)** o **Wi-Fi**, con sincronización y control bidireccional entre el móvil y una aplicación de escritorio **100% nativa en Rust (`egui`)**.

## Características Principales

- **PC 100% Rust (`egui` + `tokio` + `openh264`):**
  - Bajo consumo de memoria (~20–30 MB RAM) y vista previa acelerada por GPU (Zero-IPC).
  - Decodificación H.264 nativa en memoria con **Cisco OpenH264** (0 frames de buffer).
  - **Configuración integrada de dispositivos virtuales en Linux:**
    - Crea automáticamente el micrófono virtual **`CamCraft Mic`** en PipeWire/PulseAudio sin requerir permisos de administrador.
    - Detecta la distribución Linux (**Fedora**, **Debian/Ubuntu**, **Arch**, **openSUSE**) y ofrece instalar/activar **`CamCraft Camera` (`v4l2loopback`)** temporalmente o de forma permanente al arranque mediante Polkit (`pkexec`).
  - **Auto-inicio por USB (`ADB`):** Despierta el teléfono, abre la aplicación y arranca el servidor de streaming automáticamente desde la PC al pulsar **Conectar**.
  - **Configuración persistente:** Guarda automáticamente tus ajustes de cámara, conexión, audio, idioma y preferencias de interfaz en `~/.config/camcraft/settings.json`.
  - **Idioma Español / English:** Selector en vivo en la barra superior (detecta el idioma del sistema por defecto).
  - **Actualizaciones automáticas (GitHub Releases):** Comprueba nuevas versiones en segundo plano o de forma manual, mostrando notas de cambios y permitiendo descargar e instalar `.rpm`, `.deb` o el binario Linux directamente desde la app.
  - **Registro de eventos opcional:** Panel inferior de logs oculto por defecto y activable desde la barra superior.
- **Android (`Kotlin` + `Jetpack Compose` + `Camera2` + `MediaCodec`):**
  - Codificación H.264 Baseline de baja latencia por hardware (*zero-copy* desde GPU) + captura de audio PCM a 48 kHz.
  - Visor de cámara a **pantalla completa** (*Center-Crop* sin estiramiento) que rota automáticamente con la orientación física del teléfono.
  - **HUD flotante translúcido** en los marcos (estado/IP, iniciar/detener, visor ON/OFF, micrófono, modo AF, zoom rápido, linterna, enfoque al tacto y cambio de lente) + **sidebar deslizable** para ajustes avanzados (resolución, FPS, bitrate, zoom fino, exposición EV, rotación y espejo).
  - **Configuración persistente e idioma Español / English:** Guarda preferencias localmente en `SharedPreferences` y permite cambiar de idioma desde el sidebar.
  - **Sincronización bidireccional en tiempo real (`Teléfono <-> PC`):** Cualquier ajuste modificado en el teléfono actualiza al instante los controles de la PC y viceversa.
  - Servicio en primer plano (`ForegroundService`) para seguir transmitiendo incluso con la pantalla apagada o bloqueada.

## Estructura del Repositorio

- `pc-app/` — Cliente de escritorio en Rust (`eframe`/`egui`, `tokio`, `openh264`, `reqwest`, `v4l2loopback`, `pactl`/`pacat`).
- `android-app/` — Servidor y visor móvil en Kotlin (`Camera2`, `MediaCodec`, `AudioRecord`, `Jetpack Compose`).
- `docs/protocol.md` — Especificación del protocolo binario multiplexado `CCRF` v1.
- `scripts/setup-linux-virtual-devices.sh` — Script auxiliar CLI opcional para gestionar `v4l2loopback` y el micrófono virtual manualmente.

## Compilación

### Aplicación de PC (Linux)

```bash
cd pc-app
cargo build --release
./target/release/camcraft-pc
```

### Aplicación de Android (APK)

```bash
cd android-app
./gradlew assembleDebug
# APK generado en: app/build/outputs/apk/debug/app-debug.apk
```
