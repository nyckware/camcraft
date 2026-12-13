# CamCraft

Convierte tu teléfono Android en una **cámara web y micrófono virtual de baja latencia** en Linux, conectado por **cable USB (ADB)** o **Wi-Fi**, con sincronización y control bidireccional entre el móvil y una aplicación de escritorio **100% nativa en Rust (`egui`)**.

## Características Principales

- **PC version - Rust (`egui` + `tokio` + `openh264`):**
  - Bajo consumo de memoria y vista previa acelerada por GPU.
  - Decodificación H.264 nativa en memoria con **Cisco OpenH264**.
  - **Configuración integrada de dispositivos virtuales en Linux:**
    - Crea automáticamente el micrófono virtual **`CamCraft Mic`** en PipeWire/PulseAudio sin requerir permisos de administrador.
    - Detecta la distribución Linux (**Fedora**, **Debian/Ubuntu**, **Arch**, **openSUSE**) y ofrece instalar/activar **`CamCraft Camera` (`v4l2loopback`)** temporalmente o de forma permanente al arranque mediante Polkit (`pkexec`).
  - **Auto-inicio por USB (`ADB`):** Despierta el teléfono, abre la aplicación y arranca el servidor de streaming automáticamente desde la PC al pulsar **Conectar**.
  - **Seguridad extremo a extremo:** Handshake **ECDH P-256** autenticado por **PIN de 6 dígitos** y cifrado **AES-256-GCM** en todo el tráfico de video, audio y control.
  - **Configuración persistente:** Guarda automáticamente tus ajustes de cámara, conexión, PIN, audio, idioma, escala de interfaz y preferencias en `~/.config/camcraft/settings.json`.
  - **Ventana de Configuración (`⚙`):** Selector de idioma **Español / English**, ajuste de **tamaño de interfaz** (85%–175%), comprobación de **actualizaciones automáticas (GitHub Releases)** y sección **Acerca de** con enlace al repositorio.
  - **Registro de eventos opcional:** Panel inferior de logs oculto por defecto y activable desde la barra superior.
- **Android version (`Kotlin` + `Jetpack Compose` + `Camera2` + `MediaCodec`):**
  - Codificación H.264 Baseline de baja latencia por hardware + captura de audio PCM a 48 kHz.
  - Visor de cámara a **pantalla completa** que rota automáticamente con la orientación física del teléfono.
  - **HUD flotante translúcido** en los marcos (estado/IP, iniciar/detener, visor ON/OFF, micrófono, modo AF, zoom rápido, linterna, enfoque al tacto y cambio de lente) + **sidebar deslizable** para ajustes avanzados (resolución, FPS, bitrate, zoom fino, exposición EV, rotación y espejo).
  - **Seguridad y modo "Solo USB":** Genera un **PIN de 6 dígitos** (regenerable en cualquier momento) para cifrar la sesión con **AES-256-GCM** y permite activar el modo **"Solo USB"** (`127.0.0.1`) para bloquear conexiones por Wi-Fi.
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
./gradlew assembleRelease
# APK generado en: app/build/outputs/apk/release/app-release.apk
```
