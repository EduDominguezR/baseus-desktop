# Isla compacta y respuesta de ventana

Base de comparación: `e556f4a`. El viewport pasó de 320×200 a 240×150
puntos lógicos. Se conserva la proporción del contenido, con etiquetas de
al menos 9 puntos y sin recalcular el tamaño de las fuentes durante la animación.
El aviso sigue teniendo dos segundos de pausa, aparte de la entrada y la salida.

El antirrebote de Windows pasó de 10 a 3 segundos por dirección. Mientras hay
un aviso pendiente o visible no se empieza otro ni se reinicia su animación.
La app sigue tomando el disparador de la conexión de Windows, no de los
eventos del canal de control.

**BP1 físico: NO verificado.** Durante 24 s con el release anterior, sin mock,
`--tray --debug` registró al BP1 como «emparejado, sin enlace activo» y no
hubo isla. No se pudieron efectuar físicamente las maniobras de sacar
solo el primero, solo el segundo o ambos. No se ha inferido ni simulado
que Windows emita algún evento por el segundo auricular.

## Respuesta visible (ms)

Medida mediante clic nativo y consulta de visibilidad/minimización, a 125 %.
Conectado usa `--mock=driver`; buscando/desconectado usan Windows real.
Una muestra por casilla: no son percentiles ni una garantía de latencia.

| Tema / estado | Cerrar antes | Cerrar después | Minimizar antes | Minimizar después |
|---|---:|---:|---:|---:|
| HiFi conectado | 209,18 | 80,51 | 15,59 | 42,88 |
| HiFi buscando | 206,25 | 47,47 | 31,54 | 46,37 |
| HiFi desconectado | 204,86 | 30,72 | 15,61 | 15,26 |
| Sonoma conectado | 196,30 | 30,20 | 15,53 | 30,64 |
| Sonoma buscando | 223,21 | 46,26 | 31,54 | 47,08 |
| Sonoma desconectado | 207,15 | 45,96 | 15,47 | 15,12 |

Cerrar hacia bandeja: HiFi 47,15 → 45,82 ms; Sonoma 63,98 → 46,33 ms.
Se oculta la ventana nativa al entrar en `on_exit`, antes de enviar StopFind
y esperar 150 ms. Se conserva esa espera y la petición de apagar el tono.
Las zonas de arrastre dejan de superponerse con los botones.
El proceso termina después de ocultarse (201–249 ms en las muestras).
99 tests y Clippy con todas las features superados. Apagado del tono físico:
NO VERIFICADO sin canal de control del BP1.

## Recursos y entrega

No se aplicaron optimizaciones adicionales: las variaciones de memoria son
pequeñas y las ventanas de CPU demasiado breves para justificar cambios.
La recepción bloqueante de eventos vive en el hilo puente, no en la interfaz.
La espera identificada de 150 ms permanece solo en la salida, ya oculta.

Medianas de cinco muestras de memoria; CPU normalizada por procesadores
lógicos en una ventana de unos cinco segundos. Ventana abierta tras 8 s;
bandeja tras 60 s. Son fotografías puntuales, no una prueba de fugas ni
una medición prolongada de reposo. Bytes exactos:

| Binario / estado | Private antes | Private después | WS privado antes | WS privado después | CPU antes / después |
|---|---:|---:|---:|---:|---:|
| Todas las features, mock conectado, abierta | 52228096 | 52436992 | 35250176 | 35377152 | 0,0241 / 0,0337 % |
| Todas las features, mock conectado, bandeja | 50081792 | 50495488 | 33230848 | 33517568 | 0 / 0,0354 % |
| Producción, Windows real, abierta | 53751808 | 53108736 | 35905536 | 35393536 | 1,8093 / 1,4789 % |
| Producción, Windows real, bandeja | 54988800 | 55001088 | 37437440 | 37257216 | 0,1063 / 0,1783 % |

El release pasa de 4 897 280 a **4 896 768 B** (512 B menos; no se atribuye
a una optimización de recursos). Se mantienen todos los drivers y features
de producción. SHA-256 de `dist/AudifonosBaseus.exe`:
`64C2859EBA5A409E5BE6AB3558CC6ACDE77059696FE32A3CB55B6AAF58400E6B`.
Escaneo estático de Defender sin detecciones; checksum cotejado con el build.

Botones con ese release, sin mock: HiFi cerrar buscando/desconectado
64,67/45,97 ms; minimizar 47,17/15,67 ms; cerrar a bandeja 47,19 ms.
Sonoma: cerrar 46,87/30,76 ms; minimizar 47,23/15,26 ms; bandeja 46,35 ms.
La prueba de isla real durante 24 s no produjo avisos: el BP1 permaneció
emparejado sin enlace activo. Conexión física, eventos del segundo auricular
y duración de una isla disparada por hardware: **NO VERIFICADOS**.

Capturas antes/después en [img/isla-compacta](img/isla-compacta), ambos temas,
ventana principal e isla. A 125 %, la isla pasa de 400×250 a 300×188 píxeles;
la principal sigue en 475×800 (380×640 puntos). Capturas con mock.
Legibilidad visual comprobada a 125 %; a 100 % **NO VERIFICADA** en escritorio:
no se cambió el DPI del equipo.

Limpieza final: 2 467 084 550 B del target externo y 16 425 324 B de
fuentes exportadas, archivo temporal y binario de comparación. Se conservan
el arnés y sus datos en `%LOCALAPPDATA%\Temp\opencode\baseus-compact`,
las capturas documentadas y el respaldo del dist anterior. Sin app ni
compiladores activos al comprobar; sin target dentro del repositorio.
