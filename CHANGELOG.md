# Changelog

Todos los cambios notables de CamCraft se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el versionado sigue [SemVer](https://semver.org/lang/es/).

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
