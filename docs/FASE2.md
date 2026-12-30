# Ampliación de Audífonos

## Decisiones de compatibilidad

- El audio clásico pertenece a Windows. El modo estándar observa una conexión ya
  establecida con un auricular emparejado; no fuerza el enlace A2DP/HFP ni abre
  RFCOMM de control. Si hay un servicio BLE de batería en la misma dirección, lo
  lee una vez. Solo un valor válido hace aparecer la tarjeta global.
- Las listas de ANC y EQ se omiten cuando no hay controles. La batería es un
  conjunto opcional de indicadores. El modo estándar descarta las solicitudes
  de escritura y no aplica ajustes guardados.
- El protocolo RCSP de Redmi requiere autenticación antes de los controles.
  Las variantes sin una vía de autorización utilizable quedan limitadas al
  audio de Windows y al nivel de batería estándar, cuando esté expuesto.
  El catálogo de 36 modelos procede de [PairFree (`67877f4`)](https://github.com/Omega-Destroyer/PairFree/blob/67877f47ebce79ce2893799384f36ee48eb0e36e/docs/devices/xiaomi.md)
  (GPL-3.0, solo nombres). Los requisitos de sesión están documentados en
  [redmi-buds-linux (`e8a9b48`)](https://github.com/creeperkafasi/redmi-buds-linux/blob/e8a9b48b7c15cd4a9dec2fc9d1779a7a1bafad6a/PROTOCOL.md) (MIT).
- El anuncio BLE de proximidad solo se consume si coincide con la dirección de
  un auricular emparejado que Windows ya tenga conectado. Un ID de empresa
  `0x004C` es una declaración del anuncio, no una prueba de autenticidad.
  Si Windows presenta una dirección BLE privada distinta y no la resuelve,
  el programa no atribuye el anuncio a ese auricular.
- Windows no ofrece un socket L2CAP de cliente para AAP. El cliente optativo
  abre la interfaz de un `LibrePodsAAP` ya instalado y asociado a la dirección
  Bluetooth; usa el contrato del [PR 709 (`857ff33`)](https://github.com/arctumn/librepods/blob/857ff335b58fa35b3a76fb24d58d773f33acff29/crossplatform/windows/drivers/aap/LibrePodsAAP.h).
  Si la interfaz no existe o el auricular no responde, la conexión del sistema
  y la telemetría BLE disponible siguen funcionando. La app no instala un
  driver de kernel ni usa `usbip-win2`. El IOCTL y la ruta BLE están pendientes
  de comprobación con hardware; los tests validan el formato AAP en memoria.
- Para réplicas, la aplicación conserva el nombre comunicado por Windows.
  Puede mostrar tramas de proximidad que coincidan con la dirección del enlace o
  batería estándar. No hay una tabla de servicios AAP-BLE confirmada para
  estas réplicas; se omite el intento con servicios desconocidos.

## Puertas de medición

La [línea base](../BASELINE.md#fase-2-baseline) se tomó sobre `530959d` con los
procesos aislados en `APPDATA` temporal. El objetivo de bandeja sigue siendo
29,01 MiB de *working set* privado, con la app iniciada con `--tray --mock` y
60 s de espera antes de muestrear.

| Fase, release con `mock` | Ejecutable (B) | Bytes privados | Working set privado (B) | CPU |
| --- | ---: | ---: | ---: | ---: |
| 0 · Línea base | 4 805 120 | 47 316 992 | 30 212 096 | 0,0251 % |
| 1 · Audio estándar | 4 818 432 | 47 382 528 | 30 339 072 | 0,0000 % |
| 2 · Baseus + Redmi | 4 816 384 | 47 185 920 | 30 154 752 | 0,0000 % |
| 3 · Baseus + proximidad AirPods, antes de habilitar el cliente de kernel | 4 818 944 | 47 202 304 | 30 208 000 | 0,0501 % |
| 3 · Baseus + AirPods con cliente AAP | 4 835 840 | 47 386 624 | 30 486 528 | 0,0000 % |
| 4 · Baseus + Redmi + AirPods y réplicas | 4 837 888 | 47 165 440 | 30 117 888 | 0,0496 % |
| 5a · Baseus + JieLi | 4 819 968 | 47 341 568 | 30 478 336 | 0,0250 % |
| 5b · Baseus + JieLi + GAIA | 4 822 528 | 47 357 952 | 24 268 800 | 0,0496 % |
| 5c · Baseus + JieLi + GAIA + Sony | 4 824 064 | 47 529 984 | 30 511 104 | 0,0000 % |
| 5d · Baseus + familias anteriores + OnePlus | 4 826 112 | 47 345 664 | 30 384 128 | 0,0492 % |
| 5e · Baseus + las cinco familias | 4 828 672 | 47 280 128 | 30 285 824 | 0,0125 % |
| 6 · Baseus + las cinco familias + isla | 4 872 704 | 51 535 872 | 34 660 352 | 0,0248 % |

La fase 1 añadió 13 312 bytes al ejecutable. La bandeja quedó en 28,93 MiB;
la diferencia de working set privado respecto de la línea base fue de 126 976 B.
La fila de Redmi no incluye TOZO ni SoundPEATS, por lo que su tamaño no mide
el coste aislado del perfil Redmi.
La variante con cliente AAP añadió 16 896 B respecto de solo proximidad.
Su muestra de bandeja quedó en 29,07 MiB, unos 64 KiB por encima del techo
histórico. El mock no usa el cliente de kernel; la muestra no permite atribuir
esa diferencia al cliente.

En 5b bajó el *working set* privado en 5,92 MiB respecto de 5a, pero los
bytes privados aumentaron 16 384 B. Se registra la muestra sin atribuirle
un ahorro de memoria al driver GAIA.

Las capturas de la fase 5 usan los nombres de los modelos y una batería
simulada. El mock de interfaz no abre el protocolo: las respuestas y el
bloqueo de escrituras se comprueban por separado con tramas en memoria.

## Referencias de protocolo

| Perfil | Referencia fijada | Uso |
| --- | --- | --- |
| Proximidad AirPods | [podctl `6dd0023`](https://github.com/hmclmcbbs/podctl/tree/6dd00237d74cfb7269ec9267f065c29858b8d6cb), Apache-2.0 | Campos públicos de batería y tapa. |
| JieLi | [PairFree `67877f4`](https://github.com/Omega-Destroyer/PairFree/tree/67877f47ebce79ce2893799384f36ee48eb0e36e/docs), GPL-3.0 | Encuadre RCSP, servicios documentados y atributos de lectura. |
| GAIA | [TWS-Macro-Control `d26a15a`](https://github.com/FoxLost/TWS-Macro-Control/tree/d26a15ae36d5f9969c6790557f0d9c01fd95ae3d), licencia no confirmada | Hechos de protocolo; el parser comparte la implementación propia de T3 Pro. |
| Sony WF-C700N | [overheard `91b42ca`](https://github.com/andreabedini/overheard/tree/91b42ca704ab4ef070e442156f0f81210e5156cd), Apache-2.0; [Fast Pair Message Stream](https://developers.google.com/nearby/fast-pair/specifications/extensions/messagestream) | Servicio Fast Pair anunciado y notificación de batería. |
| OPPO TL | [QuickBuds `4c593a3`](https://github.com/spizganed/QuickBuds/tree/4c593a31a89005b0e9c334776f374cc2390a06bc), GPL-3.0 | Tramas del OnePlus Buds 4 y su ID de producto. |
| Huawei MBB | [FreeBuds6i_Assistant `9860974`](https://github.com/wtshelyx/FreeBuds6i_Assistant/tree/98609743ba9582fe2f621c4c69d848cfa9e78900), Apache-2.0 | Capturas de FreeBuds 4i, CRC y consulta de modo. |

## Isla opcional

La feature `pop-island` añade una ventana independiente de 320 × 200 puntos
centrada arriba, sin marco, transparente y siempre encima. Se abre al conectar
si hay batería o ANC confirmados; con audio estándar sin batería no se crea.
Se cierra sola a los ~5 s o con clic, Escape o Intro/Espacio si tiene foco, y se
puede reabrir con **Conexión** (`Ctrl+I`) o **Mostrar conexión** en la bandeja.

El estuche distingue los perfiles por su silueta. Se reutilizan la tipografía y
las superficies de cada tema; el color de acento queda en las barras. En el
fotograma estable, el contraste del texto principal es 14,25:1 en Hi-Fi y
12,80:1 en Sonoma, y el de las barras frente a su pista es 7,83:1 y 3,11:1.
El muelle llama la atención al conectar y al cerrar; la fase estable espera su
plazo sin solicitar repintados continuos. Los textos conservan un tamaño fijo
durante el muelle: escalar la tipografía en cada fotograma hacía crecer el atlas
de glifos compartido y dejaba unos 7,3 MB retenidos tras cerrar. Con tamaños
fijos, la isla oculta cuesta 2 392 064 B privados y 2 445 312 B de working set
privado frente a la variante sin isla.

Medido en la compilación release con todas las features y `mock`: el ejecutable
pasa de 4 781 568 a 4 872 704 B (+91 136 B) y la captura de ventana queda en
52 084 736 B privados. Cada apertura dibuja 35-37 fotogramas a 61,2-62,8 fps y
destruye el viewport entre 5,20 y 5,29 s; el clic en Sonoma lo destruye a los
2,25 s y `--mock=audio` no abre ninguno. La prueba
`island::tests::closes_after_hold_and_leaves_no_viewport` comprueba el cierre y
que no quede ninguna petición de repintado. La reapertura manual desde el botón
de la ventana y desde el menú de bandeja también se verificó.

Capturas a 125 % (isla 400 × 250 px con esquinas transparentes; ventana
475 × 800 px): [AirPods](fase2-isla-airpods.png),
[réplica](fase2-isla-clon.png), [Redmi](fase2-isla-redmi.png),
[genérico](fase2-isla-generico.png), [solo batería](fase2-isla-bateria.png),
[Sonoma](fase2-isla-sonoma.png) y [botón Conexión](fase2-isla-ventana.png).

## Paquete anterior

El ejecutable anterior de `dist/`, de tres drivers, pesaba 4 799 488 B. Su
SHA-256 antes de actualizar era
`AC141A5FB9C0B7F0533787420D2F2A4F679BE7EDD6B89A2A7E7A87BDD37F169C`.

## Validación final

Formato y Clippy con todas las features superados tras el último ajuste del
botón Conexión en Sonoma. Pruebas: 79 predeterminadas y 93 con todas las
features, sin fallos. La pasada anterior también superó Clippy predeterminado,
Baseus con mock y las seis combinaciones opcionales de CI.

Ventana de depuración, mediana de tres aperturas: 54 206 464 B privados,
37 310 464 B de working set privado y 0,0689 % CPU. Escaneo sin dispositivo:
50 425 856 B privados, 32 448 512 B de working set privado y 0,0233 % CPU.
La medición usa el mismo arnés de la línea base y APPDATA aislado.

La bandeja con isla de la fase 6 queda en 33,05 MiB de working set privado:
no cumple el objetivo histórico de 29,01 MiB. La comparación controlada con/sin
isla atribuye 2,33 MiB de working set y 2,28 MiB privados a la isla oculta.
No se recortó el working set ni se cambió el objetivo para declarar éxito.

El arnés de captura falló al pasar `-Sonoma` mediante un array a PowerShell.
La invocación directa funcionó; se corrigió el arnés y la pasada completa
terminó correctamente. La revisión visual detectó además un solapamiento del
botón con el título de Sonoma: se desplazó a la derecha y se recapturó.

Capturas finales: [Hi-Fi](fase2-final-hifi.png),
[Sonoma](fase2-final-sonoma.png) y [sin dispositivo](fase2-final-ausente.png).
Los valores y dispositivos de las capturas conectadas son simulados.

NO VERIFICADO: protocolos con audífonos físicos, lectura BAS, IOCTL LibrePodsAAP,
resolución de direcciones de proximidad, reconexión y suspensión/reanudación,
Windows 10, multi-monitor y 144 Hz. El release de producción no se ejecutó.
El checklist por modelo permanece en el README.

## Paquete final

`dist/AudifonosBaseus.exe`: 4 865 024 B, frente a 4 799 488 B anteriores
(+65 536 B). Incluye todos los perfiles y la isla, sin `mock`.
SHA-256 verificado contra `dist/SHA256SUMS.txt`:
`4921928BE7F6E418A310A694FA2EE6D1F4BEE0CD901EACAFC590D44C529ABE1B`.
Escaneo estático personalizado de Defender completado sin detecciones.
Esto no verifica el funcionamiento del ejecutable en hardware.

Última matriz: seis compilaciones release, todas por debajo de 8 000 000 B.
La pasada duró aproximadamente 10 min 11 s; no alcanzó el límite de 15 min.

| Features (sin mock) | Bytes | SHA-256 |
| --- | ---: | --- |
| Baseus | 4 737 536 | `8C654DA3C2DAA61C014FAAA23410F94F62F294A18103FABB5836CE395C57ABE3` |
| Baseus + Redmi | 4 739 584 | `A54A9104AEC1F99BEAA2CA47EC844143A5DBB0D94DD1F69862AAB1D24B60D3AC` |
| Baseus + AirPods | 4 758 016 | `B3FDD98C87A88691CB64DB6B577AE3C4A21F8368EA6718EE218488222748EEC9` |
| Baseus + genéricos | 4 749 312 | `041523D07B5E8ABD06E1CAE720F57FF73C21DDFE32DBF5DC238A9FC058AC27B9` |
| Isla sin drivers | 4 825 600 | `3CFA46F73302F7D4C18746793BCEBFFD1651EEFF6A1EC197B95149F2BFDB472B` |
| Completa | 4 865 024 | `4921928BE7F6E418A310A694FA2EE6D1F4BEE0CD901EACAFC590D44C529ABE1B` |

Validación visual de la isla: PASS en ambas paletas y en los cinco perfiles
capturados; superficies y tipografía del tema, estuche según perfil y acento
reservado a las lecturas. Apertura/cierre: PASS, 61–63 fps medidos; clic:
PASS, destruye viewport; botón y bandeja: PASS, reabren; audio sin batería:
PASS, no crea viewport. El ajuste final de Sonoma conserva el título visible.
Navegación de teclado implementada y revisada en código; recorrido completo
con teclado físico: NO VERIFICADO.

## Limpieza

`cargo clean` eliminó 15 479 archivos del target externo, que ocupaban
9 284 371 337 B. Se retiraron además 54 508 403 B de experimentos, capturas
duplicadas, datos aislados y scripts temporales de esta fase.
Se conservan la fuente y el binario de referencia en
`%TEMP%\opencode\baseus-phase2\baseline-*`, el archivo `baseline.tar` y el
respaldo del paquete anterior en `dist-anterior`. Las capturas y fuentes
definitivas permanecen en el repositorio. El SHA-256 de `dist` se volvió a
comprobar después de limpiar. No quedaron procesos de la app, cargo, rustc
ni link antes de la limpieza.
