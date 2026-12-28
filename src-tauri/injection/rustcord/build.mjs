// Génération hors ligne. Les dictionnaires restent lisibles et modifiables séparément.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Script } from "node:vm";

const root = fileURLToPath(new URL(".", import.meta.url));
const file = "menus.js";
const read = name => readFileSync(join(root, name), "utf8");
const dictionary = name => JSON.stringify(JSON.parse(read(name + ".fr.json")));
const source = read("menus.js")
    .replace("/*DORION_FR*/{}", () => dictionary("dorion"))
    .replace("/*VENCORD_FR*/{}", () => dictionary("vencord"));
new Script(source, { filename: file });
if (source.includes("URL_IMPORT")) throw Error("Le module doit rester autonome.");
mkdirSync(join(root, "dist"), { recursive: true });
writeFileSync(join(root, "dist", file), source);
