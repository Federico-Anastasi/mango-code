export const normalizeModelSearch = (value: string) =>
  value
    .toLowerCase()
    .replace(/[^\p{Letter}\p{Number}]+/gu, " ")
    .trim()
    .replace(/\s+/g, " ")

export const compactModelSearch = (value: string) => normalizeModelSearch(value).replaceAll(" ", "")

const localProvider = "mango"

/** Local models keep the order in which the configuration lists them and come first; the others go by name. */
export const compareModels = (a: { provider: { id: string }; name: string }, b: { provider: { id: string }; name: string }) => {
  const aLocal = a.provider.id === localProvider
  if (aLocal !== (b.provider.id === localProvider)) return aLocal ? -1 : 1
  return aLocal ? 0 : a.name.localeCompare(b.name)
}

type MenuModel = { provider: { id: string; name: string }; name: string; cost?: { input: number; output: number } }

/** The providers that bill their models: one model with a price is enough. */
export const paidProviders = (models: MenuModel[]) =>
  new Set(models.filter((m) => (m.cost?.input ?? 0) > 0 || (m.cost?.output ?? 0) > 0).map((m) => m.provider.id))

/** One group per provider: this PC first, then the servers by name, the paid ones last. */
export const groupModels = <T extends MenuModel>(models: T[], paid: Set<string>) => {
  const rank = (id: string) => (id === localProvider ? 0 : paid.has(id) ? 2 : 1)
  return [...new Set(models.map((m) => m.provider.id))]
    .map((category) => ({ category, items: models.filter((m) => m.provider.id === category) }))
    .sort(
      (a, b) =>
        rank(a.category) - rank(b.category) || a.items[0].provider.name.localeCompare(b.items[0].provider.name),
    )
}

export const matchesModelSearch = (query: string, values: string[]) => {
  const search = normalizeModelSearch(query)
  if (!search) return true

  const compactSearch = compactModelSearch(query)
  return values.some(
    (value) => normalizeModelSearch(value).includes(search) || compactModelSearch(value).includes(compactSearch),
  )
}
