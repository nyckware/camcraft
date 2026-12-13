# Changelog

Todos los cambios notables de CamCraft se documentan en este archivo.

El formato sigue [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y el versionado sigue [SemVer](https://semver.org/lang/es/).

## [0.1.0] - 2026-12-13

### Añadido
- Primera versión: la cámara y el micrófono de un teléfono Android funcionan como webcam y micrófono virtuales en Linux, por USB (ADB) o Wi-Fi.
- App de PC 100% Rust (`egui` + `tokio`) con vista previa en GPU y decodificación H.264 nativa (OpenH264).
- Creación automática del micrófono virtual `CamCraft Mic` (PipeWire/PulseAudio) y asistente para instalar o activar la cámara virtual `v4l2loopback`, temporal o permanente, con detección de la distribución.
- Auto-inicio de la app Android por USB desde la PC.
- App Android (Kotlin + Jetpack Compose) con visor a pantalla completa, rotación automática, HUD translúcido y sidebar de ajustes avanzados.
- Sincronización bidireccional de ajustes entre el teléfono y la PC.
- Protocolo binario multiplexado `CCRF` v1 (video, audio, control y telemetría).
