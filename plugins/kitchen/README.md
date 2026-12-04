# Kitchen

Keeps the owner's recipes, plans a week of meals and makes the shopping list.

- **Recipes** are said or pasted (headings "Ingredients"/"Suroviny" and "Steps"/"Postup"), or read
  from a page's `schema.org/Recipe` data. Private addresses are refused.
- **Plan**: no recipe twice in 7 days, recipes using the pantry first, "Avoid" and "Diet" respected.
  With too few recipes, some days stay empty.
- **Groceries**: merged by ingredient, the pantry taken off, sorted by aisle. Each item is added to
  the list named in the settings when something provides `tasks.add`; the plugin keeps its own copy
  either way.
- **Brief**: in the morning, "Tonight: <meal>".

## Limits

- Ingredients are matched by their written name: "egg" and "eggs" stay two lines.
- "Avoid" and "Diet" go by words in the recipe. They are a help, not a safety check for an allergy:
  read the ingredients yourself.
