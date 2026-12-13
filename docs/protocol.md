# Especificación del Protocolo CamCraft (`CCRF` v1)

CamCraft multiplexa **video**, **audio**, **control/telemetría** y **keepalive** sobre una única conexión TCP (puerto por defecto `7878`). Usar un único socket simplifica el reenvío por USB (`adb forward tcp:7878 tcp:7878`) y evita problemas de NAT/firewall en Wi-Fi.

---

## 1. Cabecera Binaria de Paquete (20 bytes, Big-Endian)

Todos los paquetes enviados en ambas direcciones (`Android <-> PC`) comienzan con una cabecera fija de **20 bytes**:

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|      'C'      |      'C'      |      'R'      |      'F'      |  0..4   Magic (0x43435246)
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|  Version (1)  |  PacketType   |     Flags     |  Reserved (0) |  4..8   Metadatos
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                                                               |
+                      TimestampUs (u64 BE)                     +  8..16  Microsegundos
|                                                               |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                      PayloadLen (u32 BE)                      | 16..20  Bytes de payload
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                         Payload (...)                         | 20..N
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

### Tipos de Paquete (`PacketType`)
| Valor | Nombre | Dirección | Descripción |
| :---: | :--- | :---: | :--- |
| `0x01` | `VideoH264` | Android → PC | Unidad(es) NAL H.264 en formato Annex-B (`00 00 00 01`). |
| `0x02` | `AudioFrame` | Android → PC | Frame de audio (Opus o PCM `s16le` 48 kHz mono según `Flags`). |
| `0x03` | `ControlJson` | Bidireccional | Mensaje JSON UTF-8 de control o telemetría. |
| `0x04` | `Ping` | Bidireccional | Medición de latencia RTT. |
| `0x05` | `Pong` | Bidireccional | Respuesta inmediata ecoando el `TimestampUs` del `Ping`. |

### Banderas (`Flags`)
- `0x01` (`FLAG_KEYFRAME`): El paquete de video contiene un IDR keyframe.
- `0x02` (`FLAG_CODEC_CONFIG`): El paquete contiene metadatos del códec (SPS/PPS en H.264 o cabecera Opus).
- `0x04` (`FLAG_AUDIO_OPUS`): En paquetes `AudioFrame`, indica que el payload está codificado en **Opus** (si es `0`, es PCM crudo `s16le` 48 kHz mono).

---

## 2. Mensajes de Control (`ControlJson`)

Se codifican en UTF-8 JSON con discriminador `"type"` en `snake_case`.

### Android → PC

#### `device_hello` (al establecer conexión)
```json
{
  "type": "device_hello",
  "device_model": "Pixel 8",
  "protocol_version": 1,
  "cameras": [
    {
      "id": "0",
      "name": "Trasera Principal",
      "facing": "back",
      "max_zoom": 8.0,
      "has_flash": true,
      "resolutions": ["1920x1080", "1280x720", "640x480"]
    },
    {
      "id": "1",
      "name": "Frontal",
      "facing": "front",
      "max_zoom": 4.0,
      "has_flash": false,
      "resolutions": ["1920x1080", "1280x720"]
    }
  ]
}
```

#### `telemetry` (cada ~1 segundo)
```json
{
  "type": "telemetry",
  "battery_percent": 84,
  "charging": true,
  "device_temp_c": 34.5,
  "actual_fps": 29.9,
  "video_bitrate_kbps": 4120
}
```

### PC → Android

#### `apply_settings` (sincronización completa o incremental de parámetros)
```json
{
  "type": "apply_settings",
  "camera_id": "0",
  "width": 1280,
  "height": 720,
  "fps": 30,
  "bitrate_kbps": 4000,
  "zoom": 1.0,
  "torch": false,
  "auto_focus": true,
  "exposure_ev": 0,
  "rotation_deg": 0,
  "mirror_horizontal": false,
  "mirror_vertical": false,
  "audio_enabled": true
}
```

#### `trigger_autofocus`
```json
{
  "type": "trigger_autofocus"
}
```

#### `request_keyframe`
Solicita un frame IDR inmediato (por ejemplo, tras pérdida o inicio de grabación):
```json
{
  "type": "request_keyframe"
}
```
