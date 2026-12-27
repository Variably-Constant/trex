---
title: Quantities
linkTitle: Quantities
weight: 6
---

A quantity is a number with a unit, such as `5 kg` or `20°C`. TREX reads both as one token. A condition converts the units
before it compares them, so `0.4t` and `400kg` are the same mass:

```console
$ cat sensors.log
08:00 freezer temp=-18.5°C door=closed load=120kg
08:05 cellar temp=54°F door=open load=80 kg
08:10 boiler temp=351 K door=closed load=0.4t
```

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex '\{qty}{>0°C}' sensors.log
08:05 cellar temp=54°F door=open load=80 kg
08:10 boiler temp=351 K door=closed load=0.4t
$ trex '\{qty}{>100kg}' sensors.log
08:00 freezer temp=-18.5°C door=closed load=120kg
08:10 boiler temp=351 K door=closed load=0.4t
$ trex -o '\{qty}{family:mass}' sensors.log
120kg
80 kg
0.4t
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let log = "08:00 freezer temp=-18.5°C door=closed load=120kg
08:05 cellar temp=54°F door=open load=80 kg
08:10 boiler temp=351 K door=closed load=0.4t
";
let lines = |pattern: &str| -> Vec<usize> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    (1..).zip(log.lines()).filter(|(_, line)| trex::is_match(&pattern, line.as_bytes())).map(|(n, _)| n).collect()
};
assert_eq!(lines(r"\{qty}{>0°C}"), [2, 3]);
assert_eq!(lines(r"\{qty}{>100kg}"), [1, 3]);
assert_eq!(lines(r"\{qty}{family:mass}"), [1, 2, 3]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> import trex
>>> for line in trex.Pattern(r"\{qty}{>0°C}").grep(path="sensors.log"):
...     print(line.text)
08:05 cellar temp=54°F door=open load=80 kg
08:10 boiler temp=351 K door=closed load=0.4t
>>> for line in trex.Pattern(r"\{qty}{>100kg}").grep(path="sensors.log"):
...     print(line.text)
08:00 freezer temp=-18.5°C door=closed load=120kg
08:10 boiler temp=351 K door=closed load=0.4t
>>> [m.text for line in trex.Pattern(r"\{qty}{family:mass}").grep(path="sensors.log") for m in line.matches]
['120kg', '80 kg', '0.4t']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Get-Content -Path ./sensors.log | Where-Object { Test-TrexMatch '\{qty}{>0°C}' $_ }
08:05 cellar temp=54°F door=open load=80 kg
08:10 boiler temp=351 K door=closed load=0.4t

PS> Get-Content -Path ./sensors.log | Where-Object { Test-TrexMatch '\{qty}{>100kg}' $_ }
08:00 freezer temp=-18.5°C door=closed load=120kg
08:10 boiler temp=351 K door=closed load=0.4t

PS> Select-TrexMatch '\{qty}{family:mass}' -Path ./sensors.log -Raw
120kg
80 kg
0.4t
```
{{< /tab >}}
{{< /tabs >}}

## Conditions

| Condition | Matches |
|---|---|
| `\{qty}{>5kg}`, `\{qty}{=435cm}` | A quantity by its value, in any unit of the same family. |
| `\{qty}{5kg..6kg}` | A quantity from 5 kg to 6 kg. |
| `\{qty}{family:mass}` | A quantity of this family. |
| `\{qty}{unit:kg}`, `\{qty}{unit:k*}` | A quantity by its unit, as it is written in the text. |
| `\{qty}{in:@limits.txt}` | A quantity that is equal to one in the file. |

A number in a condition always needs a unit. The name and the condition have separate braces, so `\{qty>5kg}` is not correct.
A condition finds only quantities of the same family: `\{qty}{>5kg}` never finds `20 ms`.

## Names

| Pattern | Matches |
|---|---|
| `\{qty}` | Every quantity. |
| `\Z`, `\R`, `\%` | A size, a duration or a percentage, with no space before the unit: `10MB`, `7ms`, `40%`. |
| `\{quantity}` | Every other quantity, and also `10 MB`, `7 ms` and `40 %` with a space. |

`\{qty}` is the best choice for a text that has both forms.

## Units

The three tables have every unit. Any other unit is a word, so `3 days` is the number `3` and the word `days`.

| Family | Units |
|---|---|
| `mass` | `pg`, `ng`, `µg`, `mg`, `g`, `kg`, `t`, `kt`, `Mt`, `oz`, `lb`, `lbs` |
| `length` | `nm`, `µm`, `mm`, `cm`, `dm`, `m`, `km`, `in`, `ft`, `yd`, `mi`, `nmi` |
| `area` | `mm²`, `cm²`, `m²`, `km²`, `ha`, `in²`, `ft²`, `yd²`, `mi²`, `acre`, `acres` |
| `volume` | `mm³`, `cm³`, `m³`, `in³`, `ft³`, `cc`, `ml`, `cl`, `dl`, `l`, `mL`, `cL`, `dL`, `L`, `gal`, `qt` |
| `temperature` | `°C`, `℃`, `°F`, `℉`, `K` |
| `time` | `ps`, `ns`, `µs`, `ms`, `s`, `sec`, `secs`, `min`, `mins`, `h`, `hr`, `hrs`, `d`, `w`, `y` |
| `speed` | `mm/s`, `cm/s`, `m/s`, `km/s`, `km/h`, `kmh`, `kph`, `mph`, `ft/s`, `kn` |
| `ratio` | `%`, `‰`, `ppm`, `ppb` |
| `angle` | `°`, `deg` |

Computers and networks:

| Family | Units |
|---|---|
| `data` | `B`, `kB`, `KB`, `MB`, `GB`, `TB`, `PB`, `EB`, `KiB`, `MiB`, `GiB`, `TiB`, `PiB`, `EiB`, `kb`, `mb`, `gb`, `tb`, `pb`, `Kb`, `Mb`, `Gb`, `Tb` |
| `datarate` | `bit/s`, `kbit/s`, `Mbit/s`, `Gbit/s`, `bps`, `kbps`, `Kbps`, `Mbps`, `Gbps`, `Tbps`, `B/s`, `kB/s`, `KB/s`, `MB/s`, `GB/s`, `TB/s`, `KiB/s`, `MiB/s`, `GiB/s` |
| `throughput` | `req/s`, `rps`, `qps`, `tps`, `ops/s`, `iops`, `fps`, `pps` |
| `frequency` | `mHz`, `Hz`, `kHz`, `MHz`, `GHz`, `THz`, `rpm` |
| `resolution` | `dpi`, `ppi` |

Electricity, physics and chemistry:

| Family | Units |
|---|---|
| `voltage` | `µV`, `mV`, `V`, `kV`, `MV` |
| `current` | `pA`, `nA`, `µA`, `mA`, `A`, `kA` |
| `resistance` | `mΩ`, `Ω`, `kΩ`, `MΩ`, `GΩ`, `mohm`, `ohm`, `ohms`, `kohm`, `Mohm` |
| `power` | `µW`, `mW`, `W`, `kW`, `MW`, `GW`, `TW`, `hp` |
| `energy` | `mJ`, `J`, `kJ`, `MJ`, `GJ`, `TJ`, `cal`, `kcal`, `Wh`, `kWh`, `MWh`, `GWh`, `TWh`, `eV`, `keV`, `MeV`, `GeV`, `TeV`, `BTU`, `Btu` |
| `charge` | `mAh`, `Ah`, `kAh`, `C` |
| `capacitance` | `pF`, `nF`, `µF`, `mF`, `F` |
| `inductance` | `nH`, `µH`, `mH`, `H` |
| `pressure` | `Pa`, `hPa`, `kPa`, `MPa`, `GPa`, `bar`, `mbar`, `psi`, `atm`, `mmHg` |
| `force` | `mN`, `N`, `kN`, `MN`, `lbf`, `kgf` |
| `torque` | `Nm`, `N·m`, `kNm`, `kN·m` |
| `level` | `dB` |
| `powerlevel` | `dBm` |
| `luminous` | `lm` |
| `illuminance` | `lx` |
| `amount` | `nmol`, `µmol`, `mmol`, `mol`, `kmol` |

Upper and lower case are different in a unit: `mW` is a milliwatt and `MW` is a megawatt. `KB` is 1000 bytes, `KiB` is 1024,
and `Mb` is also a megabyte. The sign for micro is `µ` or `u`. A raised number can also be a digit, as in `m2`.

## A space before the unit

| Text | What TREX reads |
|---|---|
| `5kg`, `20°C` | A quantity. |
| `5 kg`, `3.2 GHz`, `5 m/s` | A quantity, because the unit has two characters or more. |
| `5 m`, `10 s` | A quantity only near a word of the same family. |
| `5K`, `351 K` | The same, because `K` is also a short form of thousand. |
| `5 in`, `3 gal`, `1 bar`, `2 cal` | The same, because these units are also other words. |
| `-40°C` | A quantity with its sign. |
| `10-20kg` | The number `10`, a dash and `20kg`. |
| `5 min=3` | The number `5`, the word `min`, `=` and `3`. A word directly before `=` is the name of a field. |

A word of the same family is a word such as `long` for a length, `waited` for a time and `temp` for a temperature. It is at
most 32 tokens before or after the number:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex scan '\{qty}' --text 'the rope is 5 m long'
[12..15] "5 m"
$ trex scan '\{qty}' --text 'a 5K run this week'
no match
$ trex scan '\{qty}' --text 'cooled to 4.2K overnight'
[10..14] "4.2K"
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let find = |pattern: &str, text: &str| -> Vec<String> {
    let pattern = trex::parse(pattern).expect("valid pattern");
    trex::scan(&pattern, text.as_bytes()).iter().map(|s| text[s.range()].to_string()).collect()
};
assert_eq!(find(r"\{qty}", "the rope is 5 m long"), ["5 m"]);
assert!(find(r"\{qty}", "a 5K run this week").is_empty());
assert_eq!(find(r"\{qty}", "cooled to 4.2K overnight"), ["4.2K"]);
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> [m.text for m in trex.Pattern(r"\{qty}").scan("the rope is 5 m long")]
['5 m']
>>> [m.text for m in trex.Pattern(r"\{qty}").scan("a 5K run this week")]
[]
>>> [m.text for m in trex.Pattern(r"\{qty}").scan("cooled to 4.2K overnight")]
['4.2K']
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Select-TrexMatch '\{qty}' -InputObject 'the rope is 5 m long' -Raw
5 m

PS> Select-TrexMatch '\{qty}' -InputObject 'a 5K run this week' -Raw

PS> Select-TrexMatch '\{qty}' -InputObject 'cooled to 4.2K overnight' -Raw
4.2K
```
{{< /tab >}}
{{< /tabs >}}

Each family has its own list of words, for example `\{length_word}`. A [pattern file](../../pattern-files/) can replace a
list with your own.

## Number and unit in a template

`${name:value}` is the number of a saved quantity, and `${name:unit}` is its unit. Both are as in the text:

{{< tabs >}}
{{< tab name="CLI" >}}
```console
$ trex rewrite '\{qty}:q' '${q:value} [${q:unit}]' --text 'mass 5.50 kg at 3.2 GHz'
mass 5.50 [kg] at 3.2 [GHz]
```
{{< /tab >}}
{{< tab name="Rust" >}}
```rust
let text = "mass 5.50 kg at 3.2 GHz";
let pattern = trex::parse(r"\{qty}:q").expect("valid pattern");
let template = trex::Template::parse("${q:value} [${q:unit}]", &pattern.capture_names()).expect("valid template");
let changed = trex::rewrite(&pattern, &template, text.as_bytes());
assert_eq!(String::from_utf8_lossy(&changed), "mass 5.50 [kg] at 3.2 [GHz]");
```
{{< /tab >}}
{{< tab name="Python" >}}
```python
>>> trex.Pattern(r"\{qty}:q").rewrite("${q:value} [${q:unit}]", "mass 5.50 kg at 3.2 GHz")
'mass 5.50 [kg] at 3.2 [GHz]'
```
{{< /tab >}}
{{< tab name="PowerShell" >}}
```powershell
PS> Edit-TrexText '\{qty}:q' '${q:value} [${q:unit}]' -InputObject 'mass 5.50 kg at 3.2 GHz'
mass 5.50 [kg] at 3.2 [GHz]
```
{{< /tab >}}
{{< /tabs >}}
