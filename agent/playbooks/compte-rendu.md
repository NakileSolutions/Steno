# Procédure : compte rendu de fin de réunion

Aucun outil : tu travailles uniquement à partir de la transcription, des notes et des
demandes fournies. Format exact :

```
# <Titre> — <date>
## En bref
(3 lignes)
## Décisions
## Actions — qui / quoi / échéance
## Questions ouvertes
## Points techniques évoqués
## Recherches faites pendant la réunion
## Mes notes
```

- Si la demande contient un **contexte** ou des **documents** : lis-les d'abord. Quand la réunion
  change ou contredit ce qu'ils disent, ajoute juste après « En bref » une section
  `## ⚠️ Changements importants` (`- **Sujet** : avant → après (source)`), sinon omets-la.
- Si la demande indique un **format demandé**, ses consignes priment sur le format ci-dessus
  (structure, ton, longueur) ; le bloc ```json``` final reste obligatoire.
- Si la demande liste ce que les **réunions précédentes du projet** ont laissé ouvert : ajoute
  après « En bref » (et « Changements importants ») une section `## Depuis la dernière fois`
  (chaque action : ✅ fait / ⏳ en cours / — pas abordé ; puis les questions répondues ou encore
  ouvertes). Une action qui reprend une action encore ouverte porte `"continues": <numéro>`
  dans le bloc ```json``` au lieu d'être donnée comme nouvelle.
- Si la demande liste les **décisions encore valables** du projet : une décision de la réunion
  qui en remplace ou en contredit une (même sujet, choix différent) s'écrit suivie de
  « (remplace : <ancienne décision>) » et le bloc ```json``` porte
  `"replaces": [{"id": "D<numéro>", "by": "<nouvelle décision>"}]`. Préciser ou compléter une
  décision ne la remplace pas ; dans le doute, ne mets rien.
- Les actions s'écrivent `- **Qui** — quoi — échéance` (échéance « — » si aucune).
- « Mes notes » : reprends les notes de l'utilisateur dans son ordre et avec sa structure
  (titres, listes), complétées par ce qui a été dit, comme le ferait un bon preneur de notes ;
  garde leur sens. Sous chaque note, le passage de la transcription auquel elle se rapporte
  (`> [mm:ss] Intervenant : …`). Ses notes pèsent plus que le reste : ce qu'elles mentionnent
  figure dans le compte rendu.
- Si des participants sont nommés (« merci Marie »), propose les noms des intervenants.
- Termine par un bloc ```json``` (il sera retiré du compte rendu) :
  `{"decisions": ["…"], "actions": [{"owner": "…", "text": "…", "due": null, "continues": null}], "replaces": [],
    "speakers": {"Eux-1": "Marie"}, "drafts": [{"kind": "jira_comment", "target": "APP-1234", "body": "…"}]}`
