# Validación multimarcas de Audífonos

## Qué se verificó

`cargo fmt --all -- --check` y Clippy con `-D warnings` pasaron con features
predeterminadas, sin predeterminadas y con todas. Pasaron 80 pruebas con
`mock` y las mismas 80 con `--all-features`, incluidas la migración de ajustes,
la prioridad del registro de drivers y las tramas Baseus byte por byte.

| Modelo | Transporte | Pruebas automatizadas | Hardware |
| --- | --- | --- | --- |
| Baseus Bass BP1 Pro ANC | BLE GATT | El adaptador conserva los bytes originales de inicio, ANC, EQ, juego y tono. El simulador sigue el mismo flujo de la app. | Pendiente |
| TOZO NC20 Pro | BLE GATT, puente JuXin | Tramas de inicio, modos ANC y baterías; rechazo de paquetes inválidos o truncados. No hay lectura de ANC documentada en la referencia. | Experimental; pendiente verificar los UUID y el puente |
| SoundPEATS T3 Pro | RFCOMM SPP, solo emparejado | Inicio con lecturas, escritura de ANC y lectura posterior; tramas partidas, concatenadas y respuestas con error. | Experimental; pendiente verificar el servicio SPP de Windows |

La prueba del temporizador usa un reloj simulado: sin audífonos en bandeja, la
siguiente búsqueda no empieza antes de los 30 s. Si se abre la ventana mientras
espera, recupera la búsqueda en primer plano. Las comprobaciones con
dispositivos físicos están en el [README](../README.md#estado-por-modelo).

## Selección del perfil release

Se compiló una vez con cada nivel, manteniendo las mismas dependencias y
features (`--all-features`, incluido el simulador).

| `opt-level` | Ejecutable | Bytes privados en ventana `--mock` | Working set privado | CPU |
| --- | ---: | ---: | ---: | ---: |
| `s` | 5 512 192 B | 51 834 880 | 34 869 248 | 0,021 % |
| `z` | 5 946 880 B | 51 908 608 | 34 955 264 | 0,018 % |

Se eligió `s`: ahorra 434 688 B respecto de `z`. `--debug` no registró
actualizaciones de más de 20 ms durante el arranque simulado y el reposo en
ninguna de las dos variantes. Esto no mide la fluidez con hardware.
Los tres cambios de ANC se probaron también mediante UI Automation en Hi-Fi
Studio con `s` y `z`, y en ambos estilos con el simulador final. Cada cambio se
reflejó en el ajuste del dispositivo; durante esas pruebas tampoco se
registraron actualizaciones de más de 20 ms.

Con `s`, quitar `eframe/default_fonts` bajó de **5 512 192 a 4 835 840 B**
(-676 352 B). La prueba cargó las fuentes incluidas y verificó los acentos,
los números y los iconos en las dos familias Phosphor. Frente a las capturas
del paso 3, solo cambió el contador de segundos desde la última lectura:
376 píxeles en Hi-Fi Studio y 1 078 en Sonoma.

El icono RGBA de 64 × 64 se generó con la misma conversión Lanczos que hacía
la app. Sustituir la decodificación y el redimensionado al arrancar redujo el
ejecutable simulado de **4 835 840 a 4 805 120 B** (-30 720 B). `image` sigue
como dependencia transitiva de eframe. Se conservó `--debug`.

## Capturas

| Estilo | Antes | Después |
| --- | --- | --- |
| Hi-Fi Studio | [Línea base](baseline-hifi.png) | [Final](final-hifi.png) |
| Sonoma | [Línea base](baseline-sonoma.png) | [Final](final-sonoma.png) |

Ambos estilos se capturaron con Baseus simulado, a 380 × 640 lógicos
(475 × 800 píxeles a 125 %). Comparadas con el contador de batería en el mismo
estado, las diferencias se limitan al título: 959 píxeles en Hi-Fi Studio y 992
en Sonoma.

## Entorno y método

Windows 11 Pro, compilación 26300, x64, 8 procesadores lógicos; Rust 1.100.0
con MSVC. Cargo compiló en
`C:\Users\reyes\AppData\Local\baseus-build\target`, fuera de OneDrive, sin
`.cargo/config.toml` en el proyecto. Las ejecuciones usaron un `APPDATA` temporal.

Ventana abierta y ausencia de audífonos se midieron con el build de depuración;
la bandeja simulada, con el build release con `mock`, tras 60 s de espera. Se
registraron bytes privados, working set privado y CPU normalizada entre los
ocho procesadores lógicos. No se recortó el working set del proceso.

## Memoria y CPU

| Escenario | Bytes privados antes / después | Working set privado antes / después (B) | CPU antes / después |
| --- | ---: | ---: | ---: |
| Ventana `--mock`, debug (mediana de 3 ejecuciones) | 51 983 336 / 51 585 024 | 34 869 248 / 34 971 648 | 0,124 % / 0,248 % |
| Bandeja `--tray --mock` a los 60 s, release | 51 425 280 / 47 394 816 | 34 197 504 / 30 420 992 | 0,000 % / 0,000 % |
| Sin audífonos, ventana abierta, debug | 48 058 368 / 50 184 192 | 30 724 096 / 32 555 008 | 0,142 % / 0,049 % |
| Sin audífonos, bandeja, debug (muestra de 60 s) | Sin muestra previa / 50 147 328 | Sin muestra previa / 32 432 128 | Sin muestra previa / 0,030 % |

La ventana simulada cumplió la meta de bytes privados frente a la línea base;
su working set privado subió 102 400 B. El reposo abierto en debug dio una
lectura de CPU mayor en esta muestra. La bandeja simulada quedó en
**29,01 MiB de working set privado**; no se alcanzó la meta de 25 MB.

## Ejecutables y entrega

| Compilación | Bytes | SHA-256 |
| --- | ---: | --- |
| Baseus, línea base compilada | 6 329 856 | `9e85179823be5b7536d3e801873885e479c69cabbdf4b13d7f7dcc8a6a2b8a2e` |
| Baseus, final | 4 795 392 | `126282421e1367ec1aa306996f371ae23a2071518e7bb5db2ea120aac7803f97` |
| Tres drivers, final | 4 799 488 | `ac141a5fb9c0b7f0533787420d2f2a4f679be7edd6b89a2a7e7a87bdd37f169c` |
| Tres drivers con `mock`, solo para medición | 4 805 120 | No distribuido |

Las dos variantes de producción cumplen el límite de 8 000 000 B. El ejecutable
local `dist/AudifonosBaseus.exe` contiene los tres drivers y coincide con
`dist/SHA256SUMS.txt`. Defender no registró detecciones tras el escaneo del
ejecutable de entrega. No se ejecutaron los dos binarios de producción; las
pruebas de interfaz se hicieron con el simulador.

En total se hicieron siete compilaciones release: una línea base, dos para
comparar `s`/`z`, una para medir las fuentes, una para medir el icono RGBA
(reutilizada para la bandeja) y dos variantes finales.

`cargo clean` eliminó 11 245 archivos: **6 310 441 134 bytes lógicos** del
directorio externo. El ZIP original (3 745 639 B) se envió a la papelera de
Windows. Se retiraron los archivos temporales de este trabajo.
Quedó vacía la carpeta temporal `opencode\baseus-final`; Windows mantenía
abierto un identificador de la carpeta y no permitió eliminarla.
