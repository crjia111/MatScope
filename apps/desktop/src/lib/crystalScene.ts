import {
  CRYSTAL_LIMITS, CrystalError, cartesianToFractional, crystalVolume, fractionalToCartesian,
  type CrystalDocument, type Lattice, type Vector3,
} from "./crystal";

export type ConnectionMode = "neighbors" | "molecular";
export type CrystalRepetitions = 1 | 2;

export interface RenderSite {
  readonly sourceIndex: number;
  readonly symmetryId: string | null;
  readonly fractional: Vector3;
}

interface CrystalConnection {
  readonly from: number;
  readonly to: number;
  readonly image: Vector3;
  readonly distance: number;
  readonly source: "file" | ConnectionMode;
  readonly order?: number;
}

const ORIGIN: Vector3 = [0, 0, 0];
const AXES = [0, 1, 2] as const;
const IDENTITY: Lattice = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
const SITE_TOLERANCE = 1e-5;
const DISTANCE_CUTOFF = 6;
const MAX_SEARCH_WORK = 1_000_000;
const MAX_CONNECTIONS = CRYSTAL_LIMITS.displayAtoms * 6;

// Covalent radii in Å for common components of molecular crystals.
const COVALENT_RADII: Readonly<Record<string, number>> = {
  H: 0.31, B: 0.84, C: 0.76, N: 0.71, O: 0.66, F: 0.57, Si: 1.11,
  P: 1.07, S: 1.05, Cl: 1.02, Ge: 1.20, As: 1.19, Se: 1.20, Br: 1.20, I: 1.39,
};

function vector(fn: (axis: 0 | 1 | 2) => number): Vector3 {
  return [fn(0), fn(1), fn(2)];
}

function add(a: Vector3, b: Vector3): Vector3 {
  return vector((i) => a[i] + b[i]);
}

function subtract(a: Vector3, b: Vector3): Vector3 {
  return vector((i) => a[i] - b[i]);
}

function wrap(position: Vector3): Vector3 {
  return vector((i) => position[i] - Math.floor(position[i]));
}

function samePosition(a: Vector3, b: Vector3): boolean {
  return AXES.every((i) => Math.abs(a[i] - b[i] - Math.round(a[i] - b[i])) <= SITE_TOLERANCE);
}

function applyOperation(rows: Lattice, position: Vector3, offset: Vector3): Vector3 {
  return vector((i) => rows[i][0] * position[0] + rows[i][1] * position[1] + rows[i][2] * position[2] + offset[i]);
}

interface SymmetryOperation { id: string | null; rows: Lattice; offset: Vector3 }

function parseOperation(id: string, expression: string, lattice: Lattice): SymmetryOperation | undefined {
  const coordinates = expression.toLowerCase().replace(/\s/g, "").split(",");
  if (coordinates.length !== 3 || expression.length > 128) return;
  const offsets = [0, 0, 0];
  const rows: Vector3[] = [];
  for (const [axis, coordinate] of coordinates.entries()) {
    const signed = /^[+-]/.test(coordinate) ? coordinate : `+${coordinate}`;
    const terms = signed.match(/[+-](?:[xyz]|\d+(?:\/\d+|\.\d+)?)/g);
    if (!terms || terms.join("") !== signed) return;
    const row = [0, 0, 0];
    for (const term of terms) {
      const sign = term[0] === "-" ? -1 : 1;
      const variable = "xyz".indexOf(term.slice(1));
      if (variable >= 0) {
        if (row[variable]) return;
        row[variable] = sign;
      } else {
        const [numerator, denominator = "1"] = term.slice(1).split("/");
        offsets[axis] += sign * Number(numerator) / Number(denominator);
      }
    }
    rows.push([row[0], row[1], row[2]]);
  }
  if (offsets.some((offset) => !Number.isFinite(offset) || Math.abs(offset) > 100)) return;
  const rotation: Lattice = [rows[0], rows[1], rows[2]];
  if (crystalVolume(rotation) !== 1) return;
  const columns = IDENTITY.map((axis) => fractionalToCartesian(applyOperation(rotation, axis, ORIGIN), lattice));
  const dot = (a: Vector3, b: Vector3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  // A symmetry operation must preserve the lattice metric, including skewed cells.
  if (AXES.some((i) => AXES.some((j) => Math.abs(dot(columns[i], columns[j]) - dot(lattice[i], lattice[j])) >
    0.003 * Math.hypot(...lattice[i]) * Math.hypot(...lattice[j])))) return;
  return { id, rows: rotation, offset: [offsets[0], offsets[1], offsets[2]] };
}

export function crystalRenderBasis(doc: CrystalDocument) {
  const sourceSites = doc.atoms.map((atom, sourceIndex): RenderSite => ({ sourceIndex, fractional: wrap(atom.fractional), symmetryId: null }));
  const identity = { id: null, rows: IDENTITY, offset: ORIGIN };
  const declaredOps = doc.symmetry ?? [];
  const aliases = new Map<number, RenderSite[]>();
  const fallback = { sites: sourceSites, aliases: new Map<number, RenderSite[]>(), operations: [identity] as SymmetryOperation[], canExpand: false, expanded: false };
  if (!declaredOps.length) return fallback;
  // Bound malformed/oversized operation lists before allocating preview geometry.
  if (declaredOps.length > 192 || declaredOps.length * sourceSites.length > 150_000) return fallback;
  const operations = declaredOps.map(({ id, expression }) => parseOperation(id, expression, doc.lattice));
  if (operations.some((operation) => !operation)) return fallback;

  // Seed all source rows first. Coincident species or alternative occupancy rows retain their identities.
  const sites = [...sourceSites];
  const positionsBySpecies = new Map<string, Map<string, RenderSite[]>>();
  const binCount = Math.round(1 / SITE_TOLERANCE);
  const positionBin = (site: RenderSite) => vector((axis) => Math.floor(site.fractional[axis] * binCount));
  const binKey = (bin: Vector3) => bin.map((value) => (value + binCount) % binCount).join(",");
  function binsFor(site: RenderSite) {
    const { element, occupancy } = doc.atoms[site.sourceIndex];
    const key = `${element}/${occupancy}`;
    let bins = positionsBySpecies.get(key);
    if (!bins) positionsBySpecies.set(key, bins = new Map());
    return bins;
  }
  function record(site: RenderSite) {
    const bins = binsFor(site);
    const key = binKey(positionBin(site));
    const bucket = bins.get(key);
    if (bucket) bucket.push(site);
    else bins.set(key, [site]);
  }
  sourceSites.forEach(record);
  const validOps = operations.filter((operation): operation is SymmetryOperation => Boolean(operation));
  for (const operation of validOps) {
    for (const [sourceIndex, atom] of doc.atoms.entries()) {
      const fractional = wrap(applyOperation(operation.rows, atom.fractional, operation.offset));
      const site = { sourceIndex, fractional, symmetryId: operation.id };
      const [x, y, z] = positionBin(site);
      const bins = binsFor(site);
      let equivalent: RenderSite | undefined;
      nearby: for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) for (let k = -1; k <= 1; k++) {
        equivalent = bins.get(binKey([x + i, y + j, z + k]))?.find((other) => samePosition(other.fractional, fractional));
        if (equivalent) break nearby;
      }
      if (equivalent) {
        if (equivalent.sourceIndex !== sourceIndex) {
          const equivalentSites = aliases.get(sourceIndex);
          if (!equivalentSites) aliases.set(sourceIndex, [equivalent]);
          else if (!equivalentSites.includes(equivalent)) equivalentSites.push(equivalent);
        }
        continue;
      }
      if (sites.length >= CRYSTAL_LIMITS.displayAtoms) return fallback;
      sites.push(site);
      record(site);
    }
  }
  return { sites, aliases, operations: validOps, canExpand: true, expanded: sites.length > sourceSites.length };
}

function fileConnections(doc: CrystalDocument, basis: ReturnType<typeof crystalRenderBasis>): CrystalConnection[] {
  if (!doc.fileBonds?.length) return [];
  const labels = new Map<string, number>();
  const sitesBySource = new Map<number, number[]>();
  const siteIndexes = new Map(basis.sites.map((site, index) => [site, index]));
  doc.atoms.forEach(({ label }, index) => labels.set(label, labels.has(label) ? -1 : index));
  basis.sites.forEach(({ sourceIndex }, index) => {
    const sites = sitesBySource.get(sourceIndex);
    if (sites) sites.push(index);
    else sitesBySource.set(sourceIndex, [index]);
  });
  const identity = { id: null, rows: IDENTITY, offset: ORIGIN };
  const operations = new Map(basis.operations.flatMap((operation) => operation.id ? [[operation.id, operation] as const] : []));
  function endpoint(label: string, symmetry: string | undefined) {
    const sourceIndex = labels.get(label);
    if (sourceIndex === undefined || sourceIndex < 0) return;
    if (symmetry === "?") return;
    if (!symmetry || symmetry === ".") return { sourceIndex, fractional: doc.atoms[sourceIndex].fractional };
    const code = /^(\d+)(?:_([0-9])([0-9])([0-9]))?$/.exec(symmetry);
    if (!code) return;
    const operation = operations.get(code[1]) ?? (code[1] === "1" && !doc.symmetry?.length ? identity : undefined);
    if (!operation) return;
    const image: Vector3 = code[2] === undefined ? ORIGIN : [Number(code[2]) - 5, Number(code[3]) - 5, Number(code[4]) - 5];
    return { sourceIndex, fractional: add(applyOperation(operation.rows, doc.atoms[sourceIndex].fractional, operation.offset), image) };
  }
  function resolve(sourceIndex: number, fractional: Vector3) {
    const wrapped = wrap(fractional);
    const sourceMatch = sitesBySource.get(sourceIndex)?.find((site) => samePosition(basis.sites[site].fractional, wrapped));
    const alias = sourceMatch === undefined ? basis.aliases.get(sourceIndex)?.find((site) => samePosition(site.fractional, wrapped)) : undefined;
    const index = sourceMatch ?? (alias && siteIndexes.get(alias));
    if (index === undefined) return;
    return { index, image: vector((axis) => Math.round(fractional[axis] - basis.sites[index].fractional[axis])) };
  }
  const replicas = [identity, ...basis.operations];
  if (doc.fileBonds.length * replicas.length > 100_000) return [];
  const connections = new Map<string, CrystalConnection>();
  for (const bond of doc.fileBonds) {
    const a = endpoint(bond.sites[0], bond.images[0]);
    const b = endpoint(bond.sites[1], bond.images[1]);
    if (!a || !b) continue;
    for (const operation of replicas) {
      const start = applyOperation(operation.rows, a.fractional, operation.offset);
      const end = applyOperation(operation.rows, b.fractional, operation.offset);
      const left = resolve(a.sourceIndex, start);
      const right = resolve(b.sourceIndex, end);
      const distance = Math.hypot(...fractionalToCartesian(subtract(end, start), doc.lattice));
      if (!left || !right || distance < SITE_TOLERANCE) continue;
      addConnection(connections, { from: left.index, to: right.index, image: subtract(right.image, left.image), distance, source: "file", order: bond.order });
      if (connections.size > MAX_CONNECTIONS) return [];
    }
  }
  return [...connections.values()];
}

function addConnection(connections: Map<string, CrystalConnection>, edge: CrystalConnection) {
  const reverse = edge.from > edge.to || (edge.from === edge.to && (edge.image.find((value) => value !== 0) ?? 0) < 0);
  const from = reverse ? edge.to : edge.from;
  const to = reverse ? edge.from : edge.to;
  const image = reverse ? vector((axis) => -edge.image[axis]) : edge.image;
  const key = `${from}/${to}/${image.join(",")}`;
  if (!connections.has(key)) connections.set(key, { ...edge, from, to, image });
}

function inferredConnections(doc: CrystalDocument, sites: readonly RenderSite[], mode: ConnectionMode, tolerance: number) {
  const cutoff = mode === "molecular" ? 3.4 : DISTANCE_CUTOFF;
  const maxImage = vector((axis) => Math.ceil(cutoff * Math.hypot(...IDENTITY.map((v) => cartesianToFractional(v, doc.lattice)[axis]))));
  if (sites.length * maxImage.reduce((size, range) => size * (range * 2 + 1), 1) * 27 > MAX_SEARCH_WORK) return;
  const cartesian = sites.map((site) => fractionalToCartesian(site.fractional, doc.lattice));
  const radii = sites.map((site) => COVALENT_RADII[doc.atoms[site.sourceIndex].element]);
  const bins = new Map<string, number[]>();
  const binOf = (p: Vector3) => vector((axis) => Math.floor(p[axis] / cutoff));
  cartesian.forEach((position, index) => {
    const key = binOf(position).join(",");
    const bin = bins.get(key);
    if (bin) bin.push(index);
    else bins.set(key, [index]);
  });
  const images: { image: Vector3; translation: Vector3 }[] = [];
  for (let x = -maxImage[0]; x <= maxImage[0]; x++) for (let y = -maxImage[1]; y <= maxImage[1]; y++) for (let z = -maxImage[2]; z <= maxImage[2]; z++) {
    const image: Vector3 = [x, y, z];
    images.push({ image, translation: fractionalToCartesian(image, doc.lattice) });
  }
  const connections = new Map<string, CrystalConnection>();
  let checks = 0;
  for (const [from, position] of cartesian.entries()) {
    const candidates: CrystalConnection[] = [];
    let nearest = Infinity;
    for (const { image, translation } of images) {
      const center = subtract(position, translation);
      const [x, y, z] = binOf(center);
      for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) for (let k = -1; k <= 1; k++) {
        if (++checks > MAX_SEARCH_WORK) return;
        for (const to of bins.get(`${x + i},${y + j},${z + k}`) ?? []) {
          if (++checks > MAX_SEARCH_WORK) return;
          const distance = Math.hypot(...subtract(cartesian[to], center));
          if (distance < 0.35 || distance > cutoff) continue;
          if (mode === "molecular" && (!radii[from] || !radii[to] || distance > 1.18 * (radii[from] + radii[to]))) continue;
          candidates.push({ from, to, image, distance, source: mode });
          nearest = Math.min(nearest, distance);
        }
      }
    }
    for (const edge of candidates) {
      if (mode === "molecular" || edge.distance <= (1 + tolerance) * nearest + 1e-8) addConnection(connections, edge);
      if (connections.size > MAX_CONNECTIONS) return;
    }
  }
  return [...connections.values()];
}

export function crystalConnections(doc: CrystalDocument, basis: ReturnType<typeof crystalRenderBasis>, mode: ConnectionMode, tolerance = 0.1) {
  const explicit = fileConnections(doc, basis);
  if (explicit.length) return { edges: explicit, source: "file" as const };
  // Alternative sites at partial occupancy can coexist in the file; a distance graph cannot resolve their configurations.
  if (doc.atoms.some(({ occupancy }) => occupancy !== null && occupancy < 1)) return { edges: [], source: "unavailable" as const };
  const edges = inferredConnections(doc, basis.sites, mode, tolerance);
  return edges ? { edges, source: mode } : { edges: [], source: "unavailable" as const };
}

function renderAtom(doc: CrystalDocument, site: RenderSite, image: Vector3) {
  const fractional = add(site.fractional, image);
  return { ...site, ...doc.atoms[site.sourceIndex], fractional, image,
    cartesian: fractionalToCartesian(fractional, doc.lattice), bonds: [] as number[], bondOrder: [] as number[] };
}

export function crystalScene(doc: CrystalDocument, basis: readonly RenderSite[], connections: readonly CrystalConnection[], repetitions: CrystalRepetitions, showBoundary = false) {
  if (basis.length * repetitions ** 3 > CRYSTAL_LIMITS.displayAtoms) throw new CrystalError("displayLimit");
  const atoms: ReturnType<typeof renderAtom>[] = [];
  const atomIds = new Map<string, number>();
  function atomId(site: number, image: Vector3, create: boolean) {
    const key = `${site}/${image.join(",")}`;
    const id = atomIds.get(key);
    if (id !== undefined || !create || atoms.length >= CRYSTAL_LIMITS.displayAtoms) return id;
    const index = atoms.push(renderAtom(doc, basis[site], image)) - 1;
    atomIds.set(key, index);
    return index;
  }
  function connect(from: number | undefined, to: number | undefined, order: number | undefined) {
    if (from === undefined || to === undefined || from === to || atoms[from].bonds.includes(to)) return;
    atoms[from].bonds.push(to);
    atoms[to].bonds.push(from);
    atoms[from].bondOrder.push(order ?? 1);
    atoms[to].bondOrder.push(order ?? 1);
  }
  const visible = (image: Vector3) => image.every((offset) => offset >= 0 && offset < repetitions);
  for (let x = 0; x < repetitions; x++) for (let y = 0; y < repetitions; y++) for (let z = 0; z < repetitions; z++) {
    const image: Vector3 = [x, y, z];
    basis.forEach((_, index) => atomId(index, image, true));
  }
  for (let x = 0; x < repetitions; x++) for (let y = 0; y < repetitions; y++) for (let z = 0; z < repetitions; z++) {
    const image: Vector3 = [x, y, z];
    for (const connection of connections) {
      const neighbor = add(image, connection.image);
      connect(atomId(connection.from, image, false), atomId(connection.to, neighbor, showBoundary || visible(neighbor)), connection.order);
      if (showBoundary) {
        const previous = subtract(image, connection.image);
        if (!visible(previous)) connect(atomId(connection.from, previous, true), atomId(connection.to, image, false), connection.order);
      }
    }
  }
  return atoms;
}

export type CrystalSceneAtom = ReturnType<typeof crystalScene>[number];
