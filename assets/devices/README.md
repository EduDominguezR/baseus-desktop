# Máscaras de dispositivos

Cinco iconos monocromáticos de perfil, no fotografías ni representaciones
exactas del hardware. Consulta la [hoja de iconos](../../docs/iconos-bp1.png).
Las máscaras alfa tienen 64 × 64 píxeles y un byte por píxel, sin cabecera:
5 × 4 096 = 20 480 B. Se colorean al dibujar con el texto del tema.

| Máscara | Perfil | Icono y SVG | Licencia y metadatos |
| --- | --- | --- | --- |
| `airpods.bin` | AirPods, perfil original | [reicon:airpods-filled](https://api.iconify.design/reicon/airpods-filled.svg) | [MIT](https://api.iconify.design/collections?prefix=reicon) |
| `replica.bin` | Réplicas y auriculares de clase desconocida | [coolicons:earbuds-fill](https://api.iconify.design/coolicons/earbuds-fill.svg) | [MIT](https://api.iconify.design/collections?prefix=coolicons) |
| `redmi.bin` | Modelos Redmi, Xiaomi y POCO reconocidos | [mdi:earbuds](https://api.iconify.design/mdi/earbuds.svg) | [Apache-2.0](https://api.iconify.design/collections?prefix=mdi) |
| `baseus.bin` | Bass BP1 Pro y Bass BP1 Pro ANC | [mdi:earbuds-outline](https://api.iconify.design/mdi/earbuds-outline.svg) | [Apache-2.0](https://api.iconify.design/collections?prefix=mdi) |
| `generic.bin` | Sin modelo reconocido y con clase Windows `AudioVideoHeadphones` | [ph:headphones](https://api.iconify.design/ph/headphones.svg) | [MIT](https://api.iconify.design/collections?prefix=ph) |

La única modificación de los SVG es su rasterización a máscara alfa.
Los avisos de sus autores y los textos de licencia están en esta carpeta.
También se comprobó [Tabler](https://api.iconify.design/collections?prefix=tabler)
(MIT, no utilizado). [Arcticons](https://api.iconify.design/collections?prefix=arcticons)
queda fuera: Iconify lo declara CC-BY-SA-4.0.

Para añadir una máscara, verifica el SPDX de su colección en Iconify, añade
el nombre y el icono a `scripts/device-images.ps1`, ejecuta:

```powershell
powershell -NoProfile -STA -File scripts/device-images.ps1
```

El script admite SVG cuadrados formados por paths rellenos sin
transformaciones. Registra el origen y licencia en la tabla y vincula la
máscara al perfil en `app/src/device_images.rs`. En caso de duda se usan
earbuds neutros; la diadema requiere la clase explícita de Windows.
