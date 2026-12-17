import type { about as En } from "../en/about";
import type { LocaleCatalog } from "../../types";

export const about: LocaleCatalog<typeof En> = {
  youUpToDate: "У вас апошняя версія!",
  checking: "Праверка…",
  checkUpdates: "Праверыць абнаўленні",
  updateAvailable: "Даступная версія {{version}}",
  installUpdate: "Усталяваць версію {{version}}",
  installing: "Усталёўка…",
  updateFailed: "Не ўдалося ўсталяваць абнаўленне. Паспрабуйце пазней.",
  updateReadyTitle: "Абнаўленне Paparats гатова",
  updateReadyBody: "Версія Paparats {{version}} гатовая да ўсталёўкі ў Налады › Пра праграму.",
  aboutBody1: "Paparats — адабраны каталог сучасных інструментаў і утыліт.",
  aboutBody2: "Мы верым у карыснае ПЗ, прыватнасць і больш адкрытую экасістэму.",
  website: "Зыходны код",
  docs: "Дакументацыя",
  support: "Падтрымка",
  report: "Паведаміць пра праблему",
  suggestApp: "Прапанаваць праграму",
  copyright: "© 2026 удзельнікі Paparats. Ліцэнзія MIT.",
  terms: "Умовы карыстання",
  privacyPolicy: "Палітыка прыватнасці",
  licenses: "Ліцэнзіі",
  principles: {
    p1: "Адабраныя якасныя праграмы",
    p2: "Без рэкламы. Без тэлеметрыі",
    p3: "Падтрымка незалежных распрацоўшчыкаў",
    p4: "Адкрывайце схаваныя скарбы",
  },
};
