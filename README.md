# CamCraft

Convierte tu teléfono Android en una **cámara web y micrófono virtual de baja latencia** en **Linux y Windows**, conectado por **cable USB (ADB)** o **Wi-Fi**, con sincronización y control bidireccional entre el móvil y una aplicación de escritorio **100% nativa en Rust (`egui`)**.

## Características Principales

- **PC version - Rust (`egui` + `tokio` + `openh264`):**
  - Bajo consumo de memoria y vista previa acelerada por GPU.
  - Decodificación H.264 nativa en memoria con **Cisco OpenH264**.
  - **Configuración integrada de dispositivos virtuales en Linux y Windows:**
    - **Linux:** Crea automáticamente el micrófono virtual **`CamCraft Mic`** en PipeWire/PulseAudio sin requerir permisos de administrador, y detecta la distribución (**Fedora**, **Debian/Ubuntu**, **Arch**, **openSUSE**) para instalar/activar **`CamCraft Camera` (`v4l2loopback`)** temporalmente o de forma permanente al arranque mediante Polkit (`pkexec`).
    - **Windows:** Incluye cámara virtual **DirectShow** en espacio de usuario (**`camcraft-vcam.dll`** por memoria compartida YUY2, registrada automáticamente por el instalador o con un clic desde la app) y salida de micrófono virtual nativa por **WASAPI** con detección automática de **VB-Cable** / **VoiceMeeter**.
  - **Auto-inicio por USB (`ADB`) y autodescubrimiento Wi-Fi (mDNS):** Despierta el teléfono, abre la aplicación y arranca el servidor de streaming automáticamente por USB al pulsar **Conectar**, o detecta teléfonos en la red Wi-Fi local sin escribir la IP.
  - **Reconexión automática:** Reintenta reconectar por USB o Wi-Fi si la conexión se interrumpe, manteniendo activa la cámara virtual `v4l2loopback` (configurable en `⚙ Configuración`).
  - **Seguridad extremo a extremo:** Handshake **ECDH P-256** autenticado por **PIN de 6 dígitos** y cifrado **AES-256-GCM** en todo el tráfico de video, audio y control.
  - **Control remoto de cámara:** Lente, resolución, FPS, bitrate, zoom, exposición EV, **balance de blancos**, **estabilización de video**, linterna, autoenfoque, rotación/espejo y modo **Pantalla negra** sincronizado con el teléfono.
  - **Configuración persistente:** Guarda automáticamente tus ajustes de cámara, conexión, PIN, audio, idioma, escala de interfaz y preferencias en `~/.config/camcraft/settings.json` (Linux) o `%APPDATA%\CamCraft\settings.json` (Windows).
  - **Ventana de Configuración (`⚙`):** Selector de idioma **Español / English**, ajuste de **tamaño de interfaz** (85%–175%), comprobación de **actualizaciones automáticas (GitHub Releases)** y sección **Acerca de** con enlace al repositorio.
  - **Registro de eventos opcional:** Panel inferior de logs oculto por defecto y activable desde la barra superior.
- **Android version (`Kotlin` + `Jetpack Compose` + `Camera2` + `MediaCodec`):**
  - Codificación H.264 Baseline de baja latencia por hardware + captura de audio PCM a 48 kHz.
  - Visor de cámara a **pantalla completa** que rota automáticamente con la orientación física del teléfono.
  - **HUD flotante translúcido** en los marcos (estado/IP, iniciar/detener, visor ON/OFF, micrófono, modo AF, **Guía 3×3**, **Nivel** con acelerómetro, **Pantalla negra** con doble toque para salir, zoom rápido, linterna, enfoque al tacto y cambio de lente) + **sidebar deslizable** para ajustes avanzados (resolución, FPS, bitrate, zoom fino, exposición EV, **balance de blancos**, **estabilización de video**, rotación y espejo).
  - **Seguridad, mDNS y modo "Solo USB":** Genera un **PIN de 6 dígitos** (regenerable en cualquier momento) para cifrar la sesión con **AES-256-GCM**, anuncia el dispositivo por **mDNS** en Wi-Fi y permite activar el modo **"Solo USB"** (`127.0.0.1`) para bloquear conexiones por Wi-Fi.
  - **Configuración persistente e idioma Español / English:** Guarda preferencias localmente en `SharedPreferences` y permite cambiar de idioma desde el sidebar.
  - **Sincronización bidireccional en tiempo real (`Teléfono <-> PC`):** Cualquier ajuste modificado en el teléfono actualiza al instante los controles de la PC y viceversa.
  - Servicio en primer plano (`ForegroundService`) para seguir transmitiendo incluso con la pantalla apagada o bloqueada.

## Estructura del Repositorio

- `pc-app/` — Cliente de escritorio en Rust (`eframe`/`egui`, `tokio`, `openh264`, `reqwest`, `v4l2loopback`/`pactl` en Linux, memoria compartida DirectShow/`cpal` WASAPI en Windows).
- `windows-vcam/` — Filtro fuente DirectShow en C++ (`camcraft-vcam.dll`) e instalador de Windows con Inno Setup (`installer.iss`).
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

### Aplicación de PC (Windows)

```powershell
# 1. Compilar filtro DirectShow (desde x64 Native Tools Command Prompt)
cd windows-vcam
cl /LD /O2 /EHsc /std:c++17 camcraft_vcam.cpp /Fe:camcraft-vcam.dll /link /DEF:camcraft_vcam.def strmiids.lib ole32.lib oleaut32.lib advapi32.lib user32.lib

# 2. Compilar app de escritorio
cd ..\pc-app
cargo build --release
```

### Aplicación de Android (APK)

```bash
cd android-app
./gradlew assembleRelease
# APK generado en: app/build/outputs/apk/release/app-release.apk
```
