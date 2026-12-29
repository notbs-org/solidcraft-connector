# The example conveyor

Everything here is made up. Use a **test** NABS, never the one your company works with.

`conveyor.json` is the script SolidCraft builds the assembly from: a welded frame, legs with levelling feet, a drive
unit with bought motor and gearbox, rollers with bearings, sensor units, a belt and standard fasteners, 2000 or
3000 mm long.

```sh
solidcraft-cli run conveyor.json --save conveyor.sc
```

In NABS, import `suppliers.csv` and `articles.csv` under *Administration → Import*, and `stock.csv` as opening
stock. The sensor bracket and all assemblies are missing on purpose. Then
[connect](../README.md#connect) and run `solidcraft-connector open .`

1. **Open the assembly.** Choose `conveyor.sc`.
2. **Read the bill of materials.** Rollers sit on the conveyor and once more in the drive unit; the gearbox is one
   bought part, whatever is inside; the crate on the belt does not count.
3. **See what exists.** Motor, gearbox, profiles and fasteners are there.
4. **See what is missing.** The sensor bracket and the assemblies will be created. *Assign* would pick another article.
5. **Import as a draft.** Do it twice: the second time there is nothing to import.
6. **Store documents.** Drawings and picture appear with the articles in NABS.
7. **Calculate costs.** The total is incomplete, because the new sensor bracket has no price. Enter one in NABS,
   4.20 EUR for example, and calculate again.
8. **Check stock.** Gearbox, some rollers' parts and all brackets have to be ordered. The gearbox takes 21 days.
9. **Change the length.** Choose *3000 mm* under *What if …*.
10. **See the difference.** Two more legs, three more rollers, two metres more belt and profile, and what that costs.
    Nothing is saved by looking. *Compare* shows the same difference to NABS by assembly.
