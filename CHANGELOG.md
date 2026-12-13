# Changelog

Todos los cambios notables de CamCraft se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el versionado sigue [SemVer](https://semver.org/lang/es/).

## [0.1.5] - 2026-12-13

### Añadido
- Soporte completo y compilación nativa para **Windows (`x86_64`)**:
  - **Cámara virtual DirectShow (`windows-vcam/camcraft-vcam.dll`):** filtro fuente en espacio de usuario conectado por memoria compartida YUY2 (`Local\CamCraftVcamFrame_v1`) con registro directo desde la app (`regsvr32` con UAC).
  - **Micrófono virtual WASAPI (`outputs/vmic_windows.rs`):** salida nativa por WASAPI con detección automática de **VB-Cable** / **VoiceMeeter** y botón de descarga directa si no está instalado.
  - Configuración persistente en `%APPDATA%\CamCraft\settings.json`, detección de `adb.exe`, icono oficial (`assets/icon.ico`), metadatos (`build.rs` + `windows_subsystem = "windows"`) y actualizador automático para `.exe`.
  - **Instalador de Windows (Inno Setup):** genera `CamCraft-Setup-<version>-x86_64.exe` en Español/Inglés, instala en `Program Files\CamCraft`, registra automáticamente `camcraft-vcam.dll` (y la desregistra al desinstalar) y crea accesos directos.
  - Workflow de **GitHub Actions** (`.github/workflows/build-windows.yml`) que compila `camcraft-vcam.dll` + `camcraft-pc.exe`, genera el instalador y el ZIP portable, y los adjunta automáticamente en cada Release.

## [0.1.4] - 2026-12-13

### Añadido
- Cuadrícula de regla de los tercios (**Guía 3×3**) activable sobre el visor de cámara en Android (con botón debajo de **AF Auto** y estado persistente).
- **Autodescubrimiento Wi-Fi (mDNS / Zeroconf)**: el teléfono anuncia `_camcraft._tcp` automáticamente en la red local (cuando no está en modo *Solo USB*) y la app de PC lista los dispositivos detectados para conectar sin escribir la IP.
- **Reconexión automática** (USB y Wi-Fi) en la app de PC cuando se interrumpe la conexión, manteniendo la cámara virtual `v4l2loopback` activa (configurable desde `⚙ Configuración`).
- **Indicador de nivel / horizonte** sobre el visor en Android usando el acelerómetro del teléfono, con color verde al estar nivelado (`±1.5°`) y estado persistente.
- Modo **Pantalla negra** sincronizado entre PC y Android: oscurece la pantalla por completo, reduce el brillo al mínimo y desacopla el visor local sin interrumpir el video hacia la PC (activable/visible desde la PC y desde el teléfono, con doble toque para salir).
- Controles de **Balance de blancos** (`Auto`, `Luz día`, `Nublado`, `Tungsteno`, `Fluorescente`) y **Estabilización de video** (OIS/EIS) sincronizados bidireccionalmente entre PC y Android.

## [0.1.3] - 2026-12-13

### Añadido
- Cifrado de extremo a extremo **ECDH P-256 + AES-256-GCM** con autenticación mutua mediante **PIN de 6 dígitos** en PC y Android.
- Modo **"Solo USB (bloquear Wi-Fi)"** en Android, restringiendo el servidor a `127.0.0.1` cuando solo se usa cable USB.
- Ventana dedicada de **Configuración (`⚙`)** en la app de PC con selector de **Idioma**, **Tamaño de la interfaz** (escala persistente), **Actualizaciones** y sección **Acerca de** con enlace directo al repositorio en GitHub.
- Logo de CamCraft en la barra superior de la app de PC y soporte completo de icono de ventana/barra de tareas en Linux Wayland y X11 (`app_id = "camcraft"`, `StartupWMClass=camcraft`).

### Cambiado
- Botón del sidebar en la app de Android simplificado a solo icono (`☰` / `✕`).
- Empaquetado del APK cambiado a compilación **Release firmada** sin sufijo `-debug` (`camcraft-<version>.apk`).

## [0.1.2] - 2026-12-13

### Cambiado
- feat: agrega icono oficial de CamCraft y restaura redacción de README

## [0.1.1] - 2026-12-13

### Añadido
- Persistencia automática de configuración en la app de PC (`~/.config/camcraft/settings.json`) y en la app de Android (`SharedPreferences`).
- Selector de idioma **Español / English** en vivo en ambas aplicaciones (detección automática del idioma del sistema por defecto).
- Sistema de actualizaciones en la app de PC conectado a GitHub Releases (`nyckware/camcraft`), con detección automática del tipo de instalación (`.rpm`, `.deb` o binario Linux), barra de progreso y reinicio directo.
- Botón en la barra superior de la app de PC para activar o desactivar el panel de **Registro de eventos** (desactivado por defecto).

## [0.1.0] - 2026-12-13

### Añadido
- Primera versión: la cámara y el micrófono de un teléfono Android funcionan como webcam y micrófono virtuales en Linux, por USB (ADB) o Wi-Fi.
- App de PC 100% Rust (`egui` + `tokio`) con vista previa en GPU y decodificación H.264 nativa (OpenH264).
- Creación automática del micrófono virtual `CamCraft Mic` (PipeWire/PulseAudio) y asistente para instalar o activar la cámara virtual `v4l2loopback`, temporal o permanente, con detección de la distribución.
- Auto-inicio de la app Android por USB desde la PC.
- App Android (Kotlin + Jetpack Compose) con visor a pantalla completa, rotación automática, HUD translúcido y sidebar de ajustes avanzados.
- Sincronización bidireccional de ajustes entre el teléfono y la PC.
- Protocolo binario multiplexado `CCRF` v1 (video, audio, control y telemetría).
