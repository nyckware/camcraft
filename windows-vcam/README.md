# CamCraft Virtual Camera (Windows DirectShow)

Filtro fuente DirectShow en espacio de usuario (`camcraft-vcam.dll`) sin dependencias externas fuera del SDK estándar de Windows.

## Compilación con MSVC (x64 Native Tools Command Prompt)

```cmd
cl /LD /O2 /EHsc /std:c++17 camcraft_vcam.cpp /Fe:camcraft-vcam.dll /link /DEF:camcraft_vcam.def strmiids.lib ole32.lib oleaut32.lib advapi32.lib user32.lib
```

## Registro manual (requiere Administrador)

```cmd
regsvr32 camcraft-vcam.dll
```

Para desregistrar:

```cmd
regsvr32 /u camcraft-vcam.dll
```
