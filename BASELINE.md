# Línea base (antes de los cambios)

## Fase 2 baseline

Referencia: commit `530959d`, Windows x64, `CARGO_TARGET_DIR` en
`C:\Users\reyes\AppData\Local\baseus-build\target` y `APPDATA` temporal en cada
ejecución. Se conservan las cifras de producción del [informe anterior](docs/RESULTADO.md):

| Release de producción | Bytes | SHA-256 |
| --- | ---: | --- |
| Solo Baseus | 4 795 392 | `126282421e1367ec1aa306996f371ae23a2071518e7bb5db2ea120aac7803f97` |
| Baseus, TOZO y SoundPEATS | 4 799 488 | `ac141a5fb9c0b7f0533787420d2f2a4f679be7edd6b89a2a7e7a87bdd37f169c` |

La variante de tres marcas se cotejó con el ejecutable de `dist/`. La de Baseus
se registró en la fase anterior y no se recompiló para la línea base.

| Escenario medido ahora | Bytes privados | Working set privado (B) | CPU |
| --- | ---: | ---: | ---: |
| Ventana `--mock`, mediana de 3 ejecuciones de depuración | 52 072 448 | 35 078 144 | 0,1393 % |
| Bandeja `--tray --mock`, tras 60 s, release | 47 316 992 | 30 212 096 | 0,0251 % |
| Escaneo sin audífonos, depuración | 50 216 960 | 32 546 816 | 0,0585 % |

Se hizo un único release nuevo (`--all-features` de `530959d`, con las tres
marcas y `mock`): 4 805 120 B,
SHA-256 `f31bccb056f36aa3fc78ab9dc2ffaf31f638331c55787d5b19cac8a38adb3b7c`.
La bandeja dio 28,81 MiB de *working set* privado en esta muestra.
El escaneo se midió con 15 muestras tras 15 s de arranque.

[Hi-Fi Studio](docs/fase2-baseline-hifi.png),
[Sonoma](docs/fase2-baseline-sonoma.png) y [solo batería](docs/fase2-baseline-no-anc.png).
Las capturas son de 475 × 800 píxeles a 125 %. Para la última se usó una copia
temporal de `530959d` con las capacidades de ANC, EQ, juego y tono desactivadas
solo en el mock de referencia.

## Línea base original

Medido el 2026-12-28 en Windows 11 (x64, 8 procesadores lógicos, pantalla 1920x1080
a 125 % de escala), con `CARGO_TARGET_DIR=C:\Users\reyes\AppData\Local\baseus-build\target`
y `APPDATA` aislado en una carpeta temporal.

## Comprobaciones iniciales

- `cargo fmt --all -- --check`: OK
- `cargo clippy --workspace --all-targets --features audifonos-baseus/mock -- -D warnings`: OK
- `cargo test --workspace --features audifonos-baseus/mock`: OK (25 + 9 pruebas)

## Ejecutable

| Artefacto | Bytes | SHA-256 |
| --- | ---: | --- |
| `dist/AudifonosBaseus.exe` (entregado en el zip) | 6 589 440 | (el del repo) |
| `target/release/AudifonosBaseus.exe` compilado de la fuente base (Rust 1.100.0, MSVC) | 6 329 856 | `9E85179823BE5B7536D3E801873885E479C69CABBDF4B13D7F7DCC8A6A2B8A2E` |

El PE de la línea base se volvió a verificar al final: su SHA-256 coincide y
el encabezado identifica el enlazador MSVC 14.44.

Solo se hizo **un** `cargo build --release` en la línea base.

## Memoria y CPU

La ventana abierta y el caso sin audífonos se midieron con compilaciones de depuración
(como pide el enunciado). La bandeja a los 60 s se midió con el build release.
Memoria = mediana de 5 muestras a 1 s; CPU = media de `TotalProcessorTime` durante la
ventana de muestreo, normalizada a 8 procesadores lógicos.

| Escenario | Bytes privados | Working set privado | Working set total | CPU |
| --- | ---: | ---: | ---: | ---: |
| Ventana abierta `--mock` (mediana de 3 ejecuciones, debug) | 51 983 336 B (49,574 MiB) | 34 869 248 B (33,254 MiB) | 100 929 536 B (96,254 MiB) | 0,124 % |
| Ventana abierta `--mock` (ejecución para captura, debug) | 51 884 032 B (49,480 MiB) | 34 799 616 B (33,188 MiB) | 100 859 904 B (96,188 MiB) | 0,248 % |
| Bandeja a los 60 s `--tray --mock` (release) | 51 425 280 B (49,043 MiB) | 34 197 504 B (32,613 MiB) | 98 652 160 B (94,082 MiB) | 0,000 % |
| Sin audífonos reales, ventana abierta, 15 s de muestreo (debug) | 48 058 368 B (45,832 MiB) | 30 724 096 B (29,301 MiB) | 119 799 808 B (114,250 MiB) | 0,142 % |

Handles: 320 (ventana abierta `--mock`), 360 (bandeja), 367 (sin audífonos).

El escaneo activo del caso sin audífonos es de 3 s cada 4 s; la CPU de 0,142 % es la
media durante 15 s de muestreo tras 15 s de arranque.

## Capturas

- `docs/baseline-hifi.png` — tema Hi-Fi Studio, `--mock`.
- `docs/baseline-sonoma.png` — tema Sonoma, `--mock`.

Ambas a 475x800 píxeles físicos (ventana lógica 380x640 a 125 % de escala).
