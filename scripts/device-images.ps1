param([string]$Out=(Join-Path $PSScriptRoot '..\assets\devices'))
$ErrorActionPreference='Stop'
Add-Type -AssemblyName PresentationCore,WindowsBase
New-Item -ItemType Directory $Out -Force | Out-Null
$icons=[ordered]@{
 airpods='reicon/airpods-filled'
 replica='coolicons/earbuds-fill'
 redmi='mdi/earbuds'
 baseus='mdi/earbuds-outline'
 generic='ph/headphones'
}
foreach($name in $icons.Keys){
 $url="https://api.iconify.design/$($icons[$name]).svg"
 $text=(Invoke-WebRequest -UseBasicParsing $url).Content
 [xml]$svg=$text
 if($svg.SelectNodes('//*[@transform or @stroke]').Count){throw "Unsupported SVG: $url"}
 $box=$svg.DocumentElement.GetAttribute('viewBox').Split(' ',[StringSplitOptions]::RemoveEmptyEntries)
 if($box.Count -ne 4 -or $box[0] -ne '0' -or $box[1] -ne '0' -or $box[2] -ne $box[3]){
  throw "Expected a square viewBox at the origin: $url"
 }
 $drawing=New-Object Windows.Media.DrawingVisual
 $dc=$drawing.RenderOpen()
 $scale=64/[double]$box[2]
 $dc.PushTransform((New-Object Windows.Media.ScaleTransform $scale,$scale))
 foreach($node in $svg.SelectNodes('//*[local-name()="path"]')){
  $rule=if($node.GetAttribute('fill-rule') -eq 'evenodd'){'F0'}else{'F1'}
  $geometry=[Windows.Media.Geometry]::Parse("$rule $($node.GetAttribute('d'))")
  $dc.DrawGeometry([Windows.Media.Brushes]::White,$null,$geometry)
 }
 $dc.Pop();$dc.Close()
 $bitmap=New-Object Windows.Media.Imaging.RenderTargetBitmap 64,64,96,96,([Windows.Media.PixelFormats]::Pbgra32)
 $bitmap.Render($drawing)
 $rgba=New-Object byte[] 16384
 $bitmap.CopyPixels($rgba,256,0)
 $alpha=New-Object byte[] 4096
 for($i=0;$i -lt 4096;$i++){$alpha[$i]=$rgba[$i*4+3]}
 if(!($alpha|Where-Object {$_ -gt 0})){throw "Empty mask $name"}
 [IO.File]::WriteAllBytes((Join-Path $Out "$name.bin"),$alpha)
 "$name $url bytes=$($alpha.Length) sha256=$((Get-FileHash (Join-Path $Out "$name.bin")).Hash)"
}
