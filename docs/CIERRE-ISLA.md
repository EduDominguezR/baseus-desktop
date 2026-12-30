# Conexiones e iconos de dispositivo

## Punto de partida

El árbol real era `0a85135`, rama `master`, limpio. Las fases anteriores de
isla y entrega ya estaban en `7138b52` y `0a85135`; no se repitieron.
Release previo: 4 865 024 B, SHA-256
`4921928BE7F6E418A310A694FA2EE6D1F4BEE0CD901EACAFC590D44C529ABE1B`.
Las cifras previas completas permanecen en [FASE2.md](FASE2.md).

## Disparador

El aviso automático ahora nace de un DeviceWatcher de dispositivos Bluetooth
emparejados, independiente de la sesión de control. Observa
`System.Devices.Aep.IsConnected`, acepta la clase mayor Audio/Video (0x04),
ignora la enumeración inicial y aplica 10 s de antirrebote por dirección.
No usa el nombre de un dispositivo como prueba de que sea audio.

La conexión muestra también «Conectado» sin batería ni ANC. Espera hasta
1,5 s para aprovechar telemetría recibida; una lectura posterior actualiza el
aviso sin reiniciar la apertura. La desconexión cierra el aviso. El dispositivo
más reciente reemplaza al anterior. La telemetría solo se asocia si coincide
la clave del dispositivo; no se reutilizan lecturas de otro auricular.

`connection_alerts` se activa por defecto y conserva el valor guardado al
volver a cargar JSON. El botón y Ctrl+I siguen siendo manuales.
El ajuste está en el menú de clic derecho de **Conexión**, incluso sin
driver. Una fila extra recortaba controles a 380 × 640; el menú conserva
la distribución anterior sin cambiar las paletas.

El borde del viewport transparente lo pinta egui; se desactiva el segundo
borde y redondeo nativo de DWM para evitar arcos ajenos al panel. En Windows
sin esos atributos DWM, las llamadas fallan sin interrumpir la aplicación.

Dirección visual: se conservan Hi-Fi Studio y Sonoma. Energía 1, ritmo 1,
movimiento 2: solo el aviso de conexión tiene apertura/cierre animados.
Los iconos representan perfiles de auriculares, no certifican autenticidad.

## Limitaciones

El observador exige que Windows comunique la clase Bluetooth Audio/Video.
Dispositivos con clase incorrecta o desconocida quedan pendientes de validación
manual; no se infiere que sean audio a partir de nombres como «AirPods».
Las pruebas simuladas no verifican el DeviceWatcher con hardware.

96 pruebas con todas las features. Capturas del disparador anterior a los
iconos: [AirPods](conexion-airpods.png), [réplica](conexion-clone.png),
[Redmi](conexion-redmi.png), [genérico](conexion-jieli.png),
[solo batería](conexion-battery.png), [sin batería con ventana oculta](conexion-audio.png)
y [sin batería en Sonoma](conexion-audio-sonoma.png). El viewport desapareció
en todas las ejecuciones registradas. Las últimas dos capturas muestran el
contorno único tras ajustar DWM en el primer fotograma.

La compilación de medición con mock e isla pesó 4 895 744 B y la variante
sin isla 4 807 168 B: +88 576 B, por debajo de 300 KB. La primera se
compiló antes del ajuste final de contorno; la recaptura del borde usó
depuración con el ajuste.

- Con isla: `616F2EA9C92817AA8404669B817DD39D956FFBFAF74C315104C1907589F236B8`.
- Sin isla: `1A74E48D37412183B2BA03E3017A78550B8E6A055B164487475D44E30B4BBB11`.

| Release con mock, bandeja tras 60 s | Privados (B) | Working set privado (B) | CPU |
| --- | ---: | ---: | ---: |
| Con isla | 52 903 936 | 35 794 944 | 0 % |
| Sin isla | 49 958 912 | 32 911 360 | 0 % |

La isla oculta añade 2 945 024 B privados y 2 883 584 B residentes frente a
la variante comparable sin isla; ambos por debajo de 5 MB. La bandeja con
isla queda en 34,14 MiB residentes y sin ella en 31,39 MiB. Ambas superan
la meta histórica de 29,01 MiB; no todo el exceso procede de la isla.

## Iconos

Cinco máscaras de 64 × 64 en alfa de 8 bits: 20 480 B de datos y 36 954 B
con el catálogo y las licencias. Se conservaron sin RLE para
evitar código de decodificación. El rasterizador WPF se usa solo en el
script de conversión; la aplicación no añade dependencias de imagen.
La textura se carga al dibujar y se identifica por perfil y modelo. La
cabecera retiene una a la vez; la de la isla se libera al destruir su viewport.
El resorte conserva escala y opacidad, y la máscara asciende 6 puntos.

La máscara AirPods solo se selecciona para un perfil marcado como original,
demostrado por el mock. En una conexión real el nombre, una publicidad BLE
o un ID de fabricante no prueban origen Apple: un perfil no confirmado
mantiene la máscara neutra. No se añadió un detector de autenticidad.
El perfil desconocido usa el genérico.

Las capturas son de Windows a 125 %: 475 × 800 px para la ventana y 400 × 250 px
para la isla. Se conservan las [capturas de Baseus anteriores en Hi-Fi](fase2-final-hifi.png)
y [Sonoma](fase2-final-sonoma.png). En las nuevas se mantiene el tamaño, el color
y el orden de los controles; cambian el pictograma de cabecera y el menú de Conexión.
La comparación píxel a píxel, desde el panel de ANC hasta abajo y sin los
bordes laterales, no encontró diferencias mayores de 8 niveles por canal en
los controles. En Sonoma, los 453 píxeles por encima de ese umbral están
en la última fila del borde exterior.

| Mock | Ventana Hi-Fi | Isla Hi-Fi | Ventana Sonoma | Isla Sonoma |
| --- | --- | --- | --- | --- |
| Baseus, batería y ANC | [Ventana](cierre-isla/hifi-driver-main.png) | [Isla](cierre-isla/hifi-driver-island.png) | [Ventana](cierre-isla/sonoma-driver-main.png) | [Isla](cierre-isla/sonoma-driver-island.png) |
| AirPods | [Ventana](cierre-isla/hifi-airpods-main.png) | [Isla](cierre-isla/hifi-airpods-island.png) | [Ventana](cierre-isla/sonoma-airpods-main.png) | [Isla](cierre-isla/sonoma-airpods-island.png) |
| Réplica | [Ventana](cierre-isla/hifi-clone-main.png) | [Isla](cierre-isla/hifi-clone-island.png) | [Ventana](cierre-isla/sonoma-clone-main.png) | [Isla](cierre-isla/sonoma-clone-island.png) |
| Redmi | [Ventana](cierre-isla/hifi-redmi-main.png) | [Isla](cierre-isla/hifi-redmi-island.png) | [Ventana](cierre-isla/sonoma-redmi-main.png) | [Isla](cierre-isla/sonoma-redmi-island.png) |
| Genérico | [Ventana](cierre-isla/hifi-jieli-main.png) | [Isla](cierre-isla/hifi-jieli-island.png) | [Ventana](cierre-isla/sonoma-jieli-main.png) | [Isla](cierre-isla/sonoma-jieli-island.png) |
| Solo batería | [Ventana](cierre-isla/hifi-battery-main.png) | [Isla](cierre-isla/hifi-battery-island.png) | [Ventana](cierre-isla/sonoma-battery-main.png) | [Isla](cierre-isla/sonoma-battery-island.png) |
| Solo «Conectado» | [Ventana](cierre-isla/hifi-audio-main.png) | [Isla](cierre-isla/hifi-audio-island.png) | [Ventana](cierre-isla/sonoma-audio-main.png) | [Isla](cierre-isla/sonoma-audio-island.png) |

| Release con isla y mock, bandeja a 60 s | Ejecutable (B) | Privados (B) | Working set privado (B) | CPU |
| --- | ---: | ---: | ---: | ---: |
| Sin iconos | 4 904 448 | 51 621 888 | 34 770 944 | 0 % |
| Con iconos | 4 928 000 | 48 541 696 | 31 346 688 | 0,0245 % |

La feature añade **23 552 B** al ejecutable. La muestra con iconos obtuvo
29,89 MiB residentes. Los bytes comprometidos y residentes bajaron en
esta comparación; la diferencia es del proceso completo y no demuestra
que las texturas ahorren memoria. Cada textura contiene 16 KiB RGBA de
píxeles antes de subirla al renderizador.

Una repetición con los mismos ejecutables (SHA-256 cotejado, sin recompilar)
dio 51 515 392 B privados y 34 697 216 B residentes sin iconos, y
47 894 528 B privados y 30 957 568 B residentes con iconos. Ambas muestras
dieron 0 % CPU. Con iconos, las dos muestras quedaron entre **29,52 y 29,89 MiB**,
de 0,51 a 0,88 MiB por encima de 29,01 MiB. La diferencia frente a la
variante sin iconos se repite; no se aisló qué asignaciones de egui/Glow
la explican.

## Verificación final

Formato, Clippy con configuración predeterminada y completa, y siete
combinaciones opcionales probadas. La suite predeterminada con `mock` pasó
83 pruebas; todas las features, 97. Las implementaciones y fixtures de
Baseus, TOZO y SoundPEATS no cambiaron. Los mocks verificaron el cierre
del viewport, un aviso sin batería con la ventana oculta y la ausencia de
tarjetas ANC/EQ cuando no hay datos. No quedó una petición de repintado tras
destruir el viewport en la prueba de egui.

| Caso | Privados base → final (B) | Working set privado base → final (B) | CPU base → final |
| --- | ---: | ---: | ---: |
| Ventana `--mock`, debug, mediana de 3 | 52 072 448 → 55 463 936 | 35 078 144 → 38 133 760 | 0,1393 % → 0 % |
| Bandeja `--tray --mock`, release tras 60 s | 47 316 992 → 48 541 696 | 30 212 096 → 31 346 688 | 0,0251 % → 0,0245 % |
| Sin audífonos, debug | 50 216 960 → 50 208 768 | 32 546 816 → 32 485 376 | 0,0585 % → 0,0117 % |

La muestra de ventana no cumple la meta de memoria: frente a la línea base
de la fase 2 sube 3 391 488 B privados. Frente a las tres aperturas de la
entrega inmediatamente anterior (54 206 464 B), sube 1 257 472 B privados.
Con el aviso desactivado en el mismo binario, la mediana de tres aperturas
fue de 55 255 040 B privados y 37 965 824 B residentes. El aviso no explica
la diferencia frente a la base; no se identificó una fuga concreta.
No se recortó el working set. La fila «Sin audífonos» describe el proceso cuando Windows
informa Bluetooth apagado o no disponible; no verifica la CPU de un escaneo
con radio disponible.

Capturas adicionales: [sin Bluetooth disponible](cierre-isla/sin-bluetooth.png)
y [aviso sin batería con ventana oculta](cierre-isla/ventana-oculta.png).

## Estado por driver

«Con tests» cubre fixtures, análisis de tramas o comportamiento simulado,
según el perfil; no equivale a una sesión con un dispositivo físico.

| Driver | Implementado | Con tests | Verificado en hardware |
| --- | --- | --- | --- |
| Baseus | GATT, batería, ANC, EQ, juego y tono | Sí, tramas y simulador | No |
| TOZO | GATT JuXin, batería y envío ANC | Sí, fixtures | No |
| SoundPEATS | T3 Pro por RFCOMM, batería y ANC | Sí, fixtures | No |
| Redmi/Xiaomi/POCO | Solo lectura; audio y BAS cuando esté disponible | Sí, catálogo y mock | No |
| AirPods | Proximidad BLE; AAP con puente instalado | Sí, tramas y mock | No |
| Clon AirPods | Nombre Windows y telemetría disponible | Sí, identidad y mock | No |
| JieLi | RCSP GATT, batería | Sí, tramas | No |
| GAIA | Air3 Pro por RFCOMM, ANC confirmado | Sí, tramas | No |
| Airoha/Sony | Fast Pair, batería | Sí, tramas | No |
| OPPO/OnePlus | Buds 4, batería y ANC confirmado | Sí, tramas | No |
| Huawei | FreeBuds 4i, batería y ANC confirmado | Sí, tramas | No |
| Fallback universal | Audio de Windows y una lectura BAS | Sí, mock; BAS físico pendiente | No |

Las licencias y referencias de protocolos permanecen en
[FASE2.md](FASE2.md#referencias-de-protocolo). De las referencias GPL-3.0
se usaron hechos de protocolo y nombres de dispositivos. Las máscaras y
sus licencias están en [assets/devices](../assets/devices/README.md).
La [lista manual del README](../README.md#estado-por-modelo) sigue pendiente,
incluidos el aviso del DeviceWatcher con hardware, el primer emparejamiento,
BAS, LibrePodsAAP y la suspensión/reanudación.

## Presupuesto de memoria

Los 25 MB eran un objetivo inicial. El [informe anterior](RESULTADO.md#memoria-y-cpu)
midió 30 420 992 B residentes después de las optimizaciones: 29,01 MiB.
Ese resultado pasó a ser el techo. El working set privado mide páginas
residentes y no equivale a bytes privados comprometidos.

La muestra AAP de 29,07 MiB se pasó en unos 64 KiB, pero el mock nunca abrió
el cliente de kernel. La diferencia no se atribuye a AAP.

Deltas históricos frente a la fila anterior de
[FASE2.md](FASE2.md#puertas-de-medición). Son paquetes con conjuntos de features
distintos; no cuantifican el coste aislado del driver en memoria.

| Cambio histórico | Δ binario (B) | Δ privados (B) |
| --- | ---: | ---: |
| Audio estándar | +13 312 | +65 536 |
| Variante con Redmi | −2 048 | −196 608 |
| Proximidad AirPods | +2 560 | +16 384 |
| Cliente AAP | +16 896 | +184 320 |
| Réplicas | +2 048 | −221 184 |
| JieLi | −17 920 | +176 128 |
| GAIA | +2 560 | +16 384 |
| Sony | +1 536 | +172 032 |
| OnePlus | +2 048 | −184 320 |
| Huawei | +2 560 | −65 536 |

## Entorno

Windows x64, escala 125 %, toolchain Rust MSVC. `CARGO_TARGET_DIR`:
`C:\Users\reyes\AppData\Local\baseus-build\target`. La ruta se comprobó con
`cargo metadata`; no hubo `target/` ni `.cargo/config.toml` en OneDrive.
Los mocks usaron `APPDATA` temporal y se cerraron en `finally`.
No estaba instalado `sccache`. El perfil release no cambió.

## Matriz de producción

Las variantes de producción excluyen `mock`. La variante completa de
medición, con `mock`, midió 4 928 000 B; también cumple 8 000 000 B.
Los tamaños anteriores se tomaron de [FASE2.md](FASE2.md#paquete-final).

| Features | Antes (B) | Final (B) | SHA-256 final |
| --- | ---: | ---: | --- |
| Baseus | 4 737 536 | 4 740 096 | `6833BD57DE8F9D442BFD25B9F994FE45568E0E1280FB6EDC240F717E6A1F885A` |
| Baseus + Redmi | 4 739 584 | 4 741 632 | `3EB08AFF6BA1A289D2EC38E73B57CECA59798B6AC7CDED7EA9C610D33AEFF3CB` |
| Baseus + AirPods | 4 758 016 | 4 760 064 | `5C16A9FBE357804E613307F72FEB5CF820188302C869B665467FD955D639E291` |
| Baseus + genéricos | 4 749 312 | 4 751 360 | `A146BA5F270E2C1A3A57BD99CA0CF4BD384B6D1ECD829D26E957F77E137700C9` |
| Isla sola | 4 825 600 | 4 856 832 | `B910CAC62154C4A2A748EE854D51A9FCBB8093AD2EF1800B5C4297A80633B9C1` |
| Iconos solos | — | 4 758 016 | `10AD3F64A0851632AF3F32EA55802A29DBE3D058FBA0363A2200C2DD7F9E7476` |
| Completa | 4 865 024 | 4 919 808 | `4688D22ADB4B36F83FCDB471DD5A15E2F968C401430093767FDA50B47C303CF5` |

Se hicieron 11 compilaciones release: dos para medir la isla, dos para
medir los iconos y siete de producción. Las repeticiones de RAM reutilizaron
los binarios por SHA-256. El comando de validación incluyó unos 16 min de
medición y compilación. Continuó avanzando y terminó dentro de 30 min.

`dist/AudifonosBaseus.exe` y `dist/SHA256SUMS.txt` se actualizaron y cotejaron.
El release completo añade 54 784 B al paquete anterior. Defender no registró
detecciones tras el escaneo estático de la compilación; no se ejecutó el
release sin `mock`.

## Limpieza

`cargo clean` retiró 11 134 archivos y 6 598 200 843 B lógicos del target
externo. También se retiraron 11 708 393 B de datos aislados, logs, copias
de prueba y auxiliares temporales: **6 609 909 236 B** en total.
`baseus-desktop.zip` (12 435 758 B) se movió a la papelera; no cuenta como
espacio liberado. Se conservaron fuente, línea base, capturas, README,
`dist/` y el respaldo verificado del paquete anterior en
`%TEMP%\opencode\baseus-round3\dist-anterior`. Se volvió a cotejar el
SHA-256 de `dist/` tras limpiar.
