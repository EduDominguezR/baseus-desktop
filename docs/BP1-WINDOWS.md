# Estado Bluetooth de Windows y canal de control

Antes de editar, se ejecutó el release de `2ddbab4` con `--debug`, sin mock,
en esta PC. UI Automation registró «No los encontré» tras más de 20 s.
PnP enumeraba el BP1 Pro, pero los endpoints BP1 de reproducción figuraban
como desconectados (`DeviceState=8`) y la consulta WinRT de dispositivos
conectados no devolvió el BP1. El log anterior no emitía trazas de
descubrimiento. El falso negativo con el BP1 efectivamente conectado queda
**NO verificado**: que el dispositivo figure en PnP no prueba un enlace activo.
La consulta WinRT del emparejamiento sí identificó este BP1: clase mayor
`AudioVideo`, clase menor mostrada por la proyección como `ToyRobot`.
Ambos nombres, `ToyRobot` y `AudioVideoWearableHeadset`, valen `1` en WinRT:
ese BP1 sí pasaba el filtro menor. No se atribuye el fallo físico al filtro.

Se confirmaron tres defectos en el código anterior: la consulta del audio
esperaba la búsqueda del canal de control (hasta 15 s solo por BLE), la ruta
de audio descartaba clases menores y ocultaba errores de WinRT, y el watcher
solo avisaba a la isla. Además, el inventario GATT pasaba el identificador
de un servicio a `BluetoothLEDevice::FromIdAsync` y ocultaba el error.

El watcher ahora publica el estado de audio independientemente del canal de
control y despierta la búsqueda cuando Windows notifica una conexión. Los
reintentos no convierten «Conectado» en «No los encontré» mientras el enlace
del sistema siga activo. Se mantienen las consultas de control en segundo
plano. `--debug` registra los resultados del descubrimiento y sus errores.

## Isla e iconos

- El menú de bandeja guarda el valor de **Mostrar aviso al conectar**. Se
  retiraron el botón, el atajo y la apertura manual. El smoke test seleccionó
  la opción en el menú nativo y comprobó que el JSON guardó el nuevo valor.
- La prueba de egui comprueba los dos segundos de pausa tras la entrada y
  la destrucción del viewport tras la salida. Con el simulador de escritorio
  no hubo isla en el arranque ya conectado. Con un evento posterior y la
  ventana principal oculta, el viewport duró 2,80 s en total y se destruyó.
  La reconexión del canal en el simulador no emite otro aviso del sistema.
- La [hoja de iconos](iconos-bp1.png) se compuso con las máscaras reales:
  cinco alfa de 64 × 64, 20 480 B de máscaras y 38 309 B con el catálogo
  y las licencias. El BP1 y las réplicas usan earbuds; el icono de diadema
  se reserva a equipos sin modelo reconocido con clase `Headphones`.

Formato y Clippy verificados con las features predeterminadas y con todas
las features; **99 tests** pasaron. Los protocolos de los drivers y sus
fixtures no cambiaron.

## Release y prueba en esta PC

El release final con todos los perfiles, la isla y los iconos, sin `mock`,
pesa **4 897 280 B**. `dist/AudifonosBaseus.exe` y `dist/SHA256SUMS.txt`
coinciden en SHA-256
`F2F77F7A6E9729694442062ADCDD3ECFD176A6001C979CF15ECAADA6BA541A51`.
Defender no registró detecciones en el escaneo del ejecutable.

Se arrancó ese mismo ejecutable con `--debug` y `APPDATA` aislado. A las
08:11:12.166 UTC registró «audio Windows: emparejado, sin enlace activo:
Baseus Bass BP1 Pro». A las 08:11:27.216 UTC registró «canal de control:
no se encontraron los audífonos». La lectura del estado del sistema se
registró 15,05 s antes del resultado de la búsqueda del canal. El BP1 no
estableció un enlace durante la prueba: **NO verificado** el resultado con
el BP1 conectado ni el objetivo de tres segundos con hardware real.

El target externo fue
`C:\Users\reyes\AppData\Local\baseus-build\target`. `cargo clean` liberó
3 317 788 254 B y se retiraron otros 30 849 B de pruebas temporales.
Se conservó el respaldo comprobado del `dist/` anterior y no quedó la app
en ejecución.
