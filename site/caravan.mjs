// Draws the hero scene: dunes, and a caravan whose rope is a network route.

const WIDTH = 1600
const HEIGHT = 420

/** The logo's camel on a 32 x 32 grid, facing right; it is mirrored when drawn. */
const CAMEL =
  'M3.6 27.4C3.2 19.4 4.8 11.6 8.6 11.6C11.4 11.6 11.9 15.8 13.6 15.8C15.3 15.8 15.5 11.6 18.3 11.6C21.2 11.6 21.1 17.6 22.9 17.6C24.5 17.6 23.9 12.4 24 9.4C24.1 6.6 25.4 5.2 27.4 5.2C29.2 5.2 30.6 6.4 30.6 7.8C30.6 9.2 29.6 9.7 28.3 9.7C27.5 9.7 27.4 10.3 27.4 11.4C27.4 17.4 26.6 21.2 23 22.6L23 27.4L19.6 27.4L19.2 23.2L8.2 23.2L7.2 27.4Z'
const FEET = 27.4

/** Height of each dune's crest at `x`, back to front. */
const DUNES = [
  { name: 'far', crest: (x) => 210 + 46 * Math.sin(x / 260 + 0.6) + 14 * Math.sin(x / 97) },
  { name: 'middle', crest: (x) => 262 + 34 * Math.sin(x / 330 + 2.4) },
  { name: 'near', crest: (x) => 356 + 26 * Math.sin(x / 290 + 4.6) },
]

const CAMELS = [
  { x: 650, size: 104 },
  { x: 850, size: 92 },
  { x: 1034, size: 84 },
  { x: 1200, size: 72 },
]

const round = (value) => Math.round(value * 10) / 10

const dune = ({ name, crest }) => {
  const points = []
  for (let x = 0; x <= WIDTH; x += 20) points.push(`${x} ${round(crest(x))}`)
  return `<path class="dune ${name}" d="M${points.join('L')}L${WIDTH} ${HEIGHT}L0 ${HEIGHT}Z"/>`
}

const placed = ({ x, size }) => {
  const scale = size / 32
  const ground = DUNES[1].crest(x + size / 2)
  return { x, scale, top: ground - FEET * scale + 2 }
}

const camel = (place, index) =>
  `<g transform="translate(${round(place.x)} ${round(place.top)}) scale(${round(place.scale * 100) / 100})"><path class="camel" style="--step:${index}" d="${CAMEL}" transform="matrix(-1 0 0 1 32 0)"/></g>`

/** Point on a camel, in scene coordinates, from the mirrored 32 x 32 grid. */
const on = ({ x, top, scale }, gridX, gridY) => [round(x + gridX * scale), round(top + gridY * scale)]

const rope = (places) => {
  const sections = places.slice(1).map((next, index) => {
    const [fromX, fromY] = on(places[index], 23.4, 13)
    const [toX, toY] = on(next, 5, 12)
    return `M${fromX} ${fromY}Q${round((fromX + toX) / 2)} ${round(Math.max(fromY, toY) + 20)} ${toX} ${toY}`
  })
  const [lastX, lastY] = on(places.at(-1), 23.4, 13)
  const [firstX, firstY] = on(places[0], 5, 12)
  return [`M0 ${round(firstY + 26)}Q${round(firstX * 0.6)} ${round(firstY + 34)} ${firstX} ${firstY}`, ...sections, `M${lastX} ${lastY}Q${lastX + 170} ${round(lastY + 50)} ${WIDTH} ${round(lastY - 26)}`].join('')
}

const knots = (places) =>
  places
    .flatMap((place) => [on(place, 5, 12), on(place, 23.4, 13)])
    .map(([x, y]) => `<circle class="knot" cx="${x}" cy="${y}" r="5"/>`)
    .join('')

export const caravan = () => {
  const places = CAMELS.map(placed)
  const line = rope(places)
  return `<svg class="caravan" viewBox="0 0 ${WIDTH} ${HEIGHT}" preserveAspectRatio="xMidYMax slice" aria-hidden="true">${dune(DUNES[0])}${dune(DUNES[1])}<g>${places.map(camel).join('')}</g><path class="rope" d="${line}"/><path class="packets" d="${line}"/>${knots(places)}${dune(DUNES[2])}</svg>`
}
