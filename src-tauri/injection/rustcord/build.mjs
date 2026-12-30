// Génération hors ligne. Les dictionnaires restent lisibles et modifiables séparément.
import { readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Script } from "node:vm";

const root = fileURLToPath(new URL(".", import.meta.url));
const file = "menus.js";
const read = name => readFileSync(join(root, name), "utf8");
const fr = JSON.parse(read("dorion.fr.json"));
const vc = JSON.parse(read("vencord.fr.json"));
// La navigation doit fonctionner avant le premier panneau Vencord.
const navigation = {
    "Cloud": vc.Cloud, "Vencord Cloud": vc["Vencord Cloud"],
    "Performance & Extras": fr.dorion_performance.title, "Changelog": fr.dorion_changelog.title
};
if (Object.values(navigation).some(label => !label)) throw Error("Traduction de navigation manquante.");

// Une chaîne par longueur de clé. Le préfixe de chaque paire donne la
// longueur de la traduction (+32 évite les caractères de contrôle JSON).
function pack(entries) {
    const groups = {};
    for (const [key, value] of entries) {
        if (!key || typeof value !== "string" || value.length + 32 > 0xffff)
            throw Error("Traduction Vencord invalide.");
        groups[key.length] ??= "";
        groups[key.length] += String.fromCharCode(value.length + 32) + key + value;
    }
    return groups;
}
let source = read("menus.js");
for (const [name, data] of Object.entries({NAV: navigation, DORION: fr, VENCORD: pack(Object.entries(vc))})) {
    const marker = "/*" + name + "_FR*/{}";
    if (!source.includes(marker)) throw Error("Dictionnaire manquant dans menus.js : " + name);
    source = source.replace(marker, () => JSON.stringify(data));
}
new Script(source, { filename: file });
if (source.includes("URL_IMPORT")) throw Error("Le module doit rester autonome.");
mkdirSync(join(root, "dist"), { recursive: true });
writeFileSync(join(root, "dist", file), source);
