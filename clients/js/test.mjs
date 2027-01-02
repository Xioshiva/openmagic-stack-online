// Starts a server and plays on it: node clients/js/test.mjs PATH_TO_SERVER
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { mkdtemp, rm } from 'node:fs/promises'
import { connect, createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Online, OnlineError, playAddress, rememberedSeat } from './online.js'

const program = process.argv[2]
if (!program) {
  console.error('usage: node test.mjs PATH_TO_SERVER')
  process.exit(2)
}
const port = 7900 + Math.floor(Math.random() * 50) * 2
const wait = ms => new Promise(done => setTimeout(done, ms))
const deck = '16 Forest\n14 Timber Bear\n10 Trampling Boar'
const small = { format: 'open', seats: 2, pace_ms: 0 }

const data = await mkdtemp(join(tmpdir(), 'online-test-'))
// The server runs as if somebody had opened it in a window of its own, and stops as if they closed that window or
// pressed Ctrl+C in it. Its rooms are other programs in the same window.
const onWindows = process.platform === 'win32'
const powershell = (...args) => execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', ...args], { encoding: 'utf8' }).trim()
let server
const serverRuns = () => { try { return process.kill(server, 0) } catch { return false } }
process.on('exit', () => { if (serverRuns()) process.kill(server, 'SIGKILL') })
async function startServer() {
  const args = ['--listen', `127.0.0.1:${port}`, '--data', data, '--requests', '5000']
  if (onWindows) powershell('-Command', `Start-Process conhost.exe '${[program, ...args].map(a => `"${a}"`).join(' ')}'`)
  else server = spawn(program, args, { stdio: 'ignore', detached: true }).pid
  for (let i = 0; i < 100; i++) {
    const ok = await fetch(`http://127.0.0.1:${port}/health`).then(r => r.ok, () => false)
    if (ok && onWindows) server = +powershell('-Command', `(Get-NetTCPConnection -State Listen -LocalPort ${port}).OwningProcess`)
    if (ok) return
    await wait(100)
  }
  throw new Error('the server did not start')
}
async function stopServer() {
  if (onWindows) powershell('-File', fileURLToPath(new URL('close-window.ps1', import.meta.url)), server)
  else process.kill(-server, 'SIGINT')
  for (let i = 0; i < 100 && serverRuns(); i++) await wait(100)
  assert(!serverRuns(), 'the server did not stop')
}

/** A way to the server that can be cut like a cable. */
const cables = new Set()
const proxy = createServer(client => {
  const far = connect(port, '127.0.0.1')
  for (const s of [client, far]) {
    cables.add(s)
    s.on('error', () => {})
    s.on('close', () => { cables.delete(s); client.destroy(); far.destroy() })
  }
  client.pipe(far).pipe(client)
}).listen(port + 1, '127.0.0.1')
const cut = () => { for (const s of cables) s.destroy() }

/** Resolves when `is()` is true after an event, or fails. */
function until(online, kind, is, seconds = 30) {
  return new Promise((resolve, reject) => {
    if (is()) return resolve()
    const late = setTimeout(() => { off(); reject(new Error(`waited too long for ${kind}: ${is}`)) }, seconds * 1000)
    const off = online.on(kind, () => {
      if (!is()) return
      off()
      clearTimeout(late)
      resolve()
    })
  })
}

/** Storage like in a browser. */
function memory() {
  const all = new Map()
  return { getItem: k => all.get(k) ?? null, setItem: (k, v) => all.set(k, String(v)), removeItem: k => all.delete(k) }
}

/** Somebody at the table who plays by themselves, and writes down what happens. */
class Player {
  constructor(name, { at = port, every = 0 } = {}) {
    this.name = name
    this.every = every
    this.storage = memory()
    this.online = new Online(`127.0.0.1:${at}`, { client: 'test', storage: this.storage, waits: Array(40).fill(150) })
    this.events = []
    this.problems = []
    this.paused = false
    this.online.on('update', u => this.goOn(u))
    this.online.on('problem', e => this.problems.push(e))
  }

  goOn(update) {
    const part = `${update.game} ${update.match?.game}`
    if (part !== this.part) [this.part, this.events, this.before] = [part, [], update.match ? update.seen - update.events.length : 0]
    assert.equal(update.missed, 0)
    assert.equal(update.undone, 0)
    this.events.push(...update.events)
    assert.equal(this.before + this.events.length, update.seen)
    this.decide()
  }

  /** Answers the newest question: lands, creatures, all attacks, and now and then no answer in time. */
  async decide() {
    const { update } = this.online
    if (update?.match?.next?.ready[update.seat] === false) return this.beside?.(update.match)
    const options = update?.decision?.options
    const key = `${update?.game} ${update?.revision}`
    if (!options || this.paused || this.answered === key) return
    this.answered = key
    const has = name => options.find(o => o.choice?.[name] !== undefined)
    const word = (...words) => options.find(o => words.includes(o.choice))
    const option = has('play_land') ?? has('cast') ?? has('attack') ?? word('keep', 'pass', 'done', 'auto_pay') ?? options[0]
    try {
      if (this.every) await wait(this.every)
      if (this.ahead) await this.lookAhead(update, option)
      await this.online.request('choose', { revision: update.revision, game: update.game, option: option.index })
    } catch (e) {
      assert(e instanceof OnlineError)
      assert(['connection', 'stale', 'game_over', 'bad_request'].includes(e.code), `${e.code}: ${e.message}`)
      this.answered = null
    }
  }

  /** What it would cost and how the fight would end. The answers come in the order of the questions, each to its own. */
  async lookAhead({ revision, game }, { index, choice }) {
    const { online, ahead } = this
    const moment = { revision, game }
    if (choice.cast !== undefined) {
      const ask = fields => online.request('payment', { ...moment, ...fields })
      const [cast, now] = await Promise.all([ask({ option: index }), ask({})])
      assert.equal(now.payment, null)
      ahead.paid.push(cast.payment)
    }
    if (choice.attack) {
      const plan = [{ creature: choice.attack.attacker, against: choice.attack.defender }]
      ahead.fights.push(await online.request('foresee_fight', { ...moment, plan }))
    }
  }

  async getReady(list = deck) {
    await this.online.request('prefs', { stops: 'useful', auto_pay: true })
    await this.online.request('deck', { list, name: 'Bears' })
    await this.online.request('ready', { ready: true })
  }

  over() {
    const result = ({ match, view }) => match ? match.result : view.result
    return until(this.online, 'update', () => this.online.update && result(this.online.update) && this.online.room.phase === 'over')
  }
}

/** All events of the game as the server tells them to somebody who has none. This takes the seat. */
async function wholeStory(player) {
  const seat = rememberedSeat(player.storage)
  const again = new Online(seat.address)
  const said = []
  again.on('said', m => said.push(m.text))
  await again.resume(seat)
  await until(again, 'update', () => again.update)
  const { events } = again.update
  again.close()
  return { events, said }
}

const step = async (name, work) => {
  const start = Date.now()
  await work()
  console.log(`ok: ${name} (${((Date.now() - start) / 1000).toFixed(1)} s)`)
}

try {
  await step('addresses', () => {
    const is = (typed, url, secure) => assert.equal(playAddress(typed, secure), url)
    is('localhost:7777', 'ws://localhost:7777/play')
    is(' localhost ', 'ws://localhost/play')
    is('192.168.1.5', 'ws://192.168.1.5/play')
    is('[::1]:7777', 'ws://[::1]:7777/play')
    is('play.example.org', 'wss://play.example.org/play')
    is('example.org:7777', 'ws://example.org:7777/play')
    is('example.org:7777', 'wss://example.org:7777/play', true)
    is('http://example.org/table/index.html#room=KXP7QD', 'ws://example.org/table/play')
    is('https://example.org', 'wss://example.org/play')
    is('wss://example.org/play', 'wss://example.org/play')
    for (const wrong of ['', '  ', 'two words', 'http://', 'a b:70', 'x:99999']) assert.throws(() => playAddress(wrong), OnlineError, wrong)
  })

  await step('messages that make no sense change nothing', async () => {
    const online = new Online('localhost:1')
    const { warn } = console
    console.warn = () => {}
    const got = []
    for (const kind of ['room', 'update', 'said', 'emoted', 'voice', 'bye']) online.on(kind, m => got.push(m))
    const seats = [{ kind: 'free' }]
    for (const m of [
      null, 7, [], {}, { type: 'constructor' }, { type: 'on' }, { type: 'later' }, { type: 'room' },
      { type: 'room', room: 'X', phase: 'lobby', options: {}, game: 0, host: 0, you: 3, seats },
      { type: 'room', room: 'X', phase: 'lobby', options: {}, game: 0, host: 0, you: 0, seats: [{ kind: 'player', name: {} }] },
      { type: 'update', game: 1, revision: 0, seat: 0, names: ['a'], events: [], seen: -1, view: { players: [] }, decision: null },
      { type: 'update', game: 1, revision: 0, seat: 0, names: ['a'], events: [], seen: 0, view: { players: [] }, decision: null,
        match: { best_of: 3, game: 1, wins: [0, 0], results: [], result: null, next: { ready: [false, false], chooser: 0 } } },
      { type: 'update', game: 1, revision: 0, seat: 0, names: ['a'], events: [], seen: 0, view: { players: [] }, decision: null,
        after: [{ hand: 'all', left: 1, shown: true }] },
      { type: 'payment', id: 1, payment: { objects: 'all' } }, { type: 'fight_foreseen', id: 1, gone: [1], players: [] },
      { type: 'emoted', seat: 0, emote: { html: 1 } }, { type: 'said', seat: 0, name: 'x', text: { html: 1 } }, { type: 'voice', seat: 0, level: 'loud' }, { type: 'bye' },
    ]) online.read(m)
    assert.deepEqual(got, [])
    online.read({ type: 'room', room: 'X', phase: 'lobby', options: {}, game: 0, host: 0, you: 0, seats, new_field: 1 })
    online.read({ type: 'voice', seat: 0, level: 7 })
    assert.deepEqual([got.length, got[1]], [2, { seat: 0, level: 1 }])
    console.warn = warn
    await assert.rejects(online.request('ping'), { code: 'connection' })
    await assert.rejects(online.create('Ann'), { code: 'connection' })
    assert.equal(online.status.state, 'closed')
  })

  await startServer()

  await step('a deck list from elsewhere, in a real format', async () => {
    const online = new Online(`localhost:${port}`)
    await online.create('Ann', { format: 'modern', seats: 2 })
    assert(online.welcome.formats.find(f => f.id === 'modern').banned.length > 20)
    const deck = list => online.request('deck', { list })
    assert.equal(await deck('4 Lightning Bolt\n56 Mountain'), undefined)
    const { notes } = await deck('4x lightning bolt (2x2) 117 [Burn]\n56x Mountain (one) 275 [Land]\n1x Duress (m21) 96 [Maybeboard{noDeck}]')
    assert.equal(notes.length, 1)
    await assert.rejects(deck('4 Black Lotus\n56 Mountain'), e => e.code === 'deck' && e.problems[0].card === 'Black Lotus')
    await online.leave()
  })

  await step('a whole game between two', async () => {
    const [ann, ben] = [new Player('Ann'), new Player('Ben')]
    const { online } = ann
    await online.create('Ann', small)
    assert.equal(online.room?.you ?? 0, 0)
    await ben.online.join(online.seat.room.toLowerCase(), 'Ben')
    await until(online, 'room', () => online.room?.seats[1].name === 'Ben')
    const heard = []
    ben.online.on('said', m => heard.push(m))
    ben.online.on('voice', m => heard.push(m.level))
    await ann.getReady()
    await assert.rejects(online.request('start'), { code: 'not_ready' })
    await assert.rejects(ben.online.request('start'), { code: 'not_host' })
    await ben.getReady()
    await online.request('say', { text: '<b>hi</b>' })
    online.voice(0.5)
    await online.request('start')
    await Promise.all([ann.over(), ben.over()])
    assert(ann.events.length > 200)
    assert.deepEqual(heard.slice(0, 2), [{ seat: 0, name: 'Ann', text: '<b>hi</b>', number: 1 }, 0.5])

    const numbers = online.update.view.battlefield.map(c => c.card)
    await online.cards([...numbers, ...Array.from({ length: 450 }, (_, i) => i), 0xfffffff])
    assert(numbers.length > 0)
    assert(numbers.every(n => online.definitions.get(n).name))
    assert(online.definitions.size >= 451)
    assert.equal(online.definitions.get(0xfffffff), null)
    const record = await online.record()
    assert(record.actions.length > 50)

    for (const p of [ann, ben]) {
      const { events, said } = await wholeStory(p)
      assert.deepEqual(p.events, events)
      assert.deepEqual(said, ['<b>hi</b>'])
      // The other connection took the seat, and this one does not fight for it.
      await until(p.online, 'status', () => p.online.status.state === 'closed')
      assert.equal(p.online.status.why.code, 'taken_over')
      assert(rememberedSeat(p.storage))
    }
    // Here is where somebody presses a button to play on here.
    await online.comeBack()
    assert.equal(online.status.state, 'open')
    await online.leave()
    assert.equal(rememberedSeat(ann.storage), null)
    assert.equal(online.status.state, 'closed')
    ben.online.close()
  })

  await step('two people and two bots', async () => {
    const [ann, ben] = [new Player('Ann'), new Player('Ben')]
    const { online } = ann
    await online.create('Ann', { ...small, seats: 4 })
    await ben.online.join(online.seat.room, 'Ben')
    for (const seat of [2, 3]) await online.request('bot', { seat, bot: online.welcome.bots[0], list: deck })
    await Promise.all([ann.getReady(), ben.getReady()])
    await online.request('start')
    ann.ahead = { paid: [], fights: [] }
    const shown = []
    ben.online.on('emoted', m => shown.push(m))
    assert(['emote', 'after', 'payment', 'foresee_fight'].every(what => online.can(what)) && !online.can('fly'))
    await online.emote('nice')
    await assert.rejects(online.emote('<b>'), { code: 'bad_request' })
    await assert.rejects(online.showHand(), { code: 'illegal' })
    await Promise.all([ann.over(), ben.over()])
    assert.equal(online.update.names.length, 4)
    assert.deepEqual(shown, [{ seat: 0, emote: 'nice' }])
    const { paid, fights } = ann.ahead
    assert(paid.length && paid.every(p => p.objects.length > 0 && p.life === 0))
    assert(fights.length && fights.every(f => f.players[0].damage > 0 && f.players[0].player !== 0))
    await assert.rejects(online.request('payment', { revision: 0 }), { code: 'game_over' })

    // Afterwards they look at what would have come.
    const after = seat => ben.online.update.after[seat]
    const { left } = after(0)
    await online.nextCard()
    await until(ben.online, 'update', () => after(0).left === left - 1)
    assert.equal(after(0).next, undefined)
    await online.showHand()
    await online.showHand(3)
    await until(ben.online, 'update', () => after(3).shown)
    assert.deepEqual([after(0).next.length, after(0).hand, after(1).shown], [1, online.update.after[0].hand, false])
    await assert.rejects(online.showHand(1), { code: 'bad_request' })
    // And another one in the same room.
    await Promise.all([ann.getReady(), ben.getReady()])
    await online.request('start')
    await until(online, 'update', () => online.update.game === 2)
    // Somebody who was away when it began gets all of it.
    const late = new Online(`127.0.0.1:${port}`)
    late.update = { game: 1, seen: 100 }
    await late.resume(ben.online.seat)
    await until(late, 'update', () => late.update.game === 2)
    assert.deepEqual([late.update.missed, late.update.undone, late.update.events.length], [0, 0, late.update.seen])
    await late.leave()
    await ann.over()
    assert.equal(ann.part, '2 undefined')
    await online.leave()
  })

  await step('a match of several games', async () => {
    const [ann, ben] = [new Player('Ann'), new Player('Ben')]
    const { online } = ann
    await online.create('Ann', { ...small, best_of: 3 })
    await ben.online.join(online.seat.room, 'Ben')
    const list = `${deck}\n\nSideboard\n3 Rushing Raider`
    await Promise.all([ann.getReady(list), ben.getReady(list)])
    await online.request('start')
    await until(online, 'update', () => online.update?.view.turn > 1)
    await assert.rejects(online.sideboard(), { code: 'illegal' })
    await online.request('concede')
    await until(online, 'update', () => online.update.match.next)
    assert.deepEqual([online.update.match.wins, online.update.match.next.ready], [[0, 1], [false, false]])
    assert.equal(online.room.phase, 'playing')

    // Three raiders for three bears.
    const { deck: mine } = online.update.match.next
    const change = (cards, name, by) => [...cards.filter(c => c[0] !== name), [name, (cards.find(c => c[0] === name)?.[1] ?? 0) + by]].filter(c => c[1])
    const swap = (cards, by) => change(change(cards, 'Rushing Raider', by), 'Timber Bear', -by)
    await assert.rejects(online.sideboard({ main: swap(mine.main, 4), sideboard: [] }), { code: 'illegal' })
    await online.sideboard({ main: swap(mine.main, 3), sideboard: swap(mine.sideboard, -3) })
    await until(ben.online, 'update', () => ben.online.update.match.next?.ready[0])
    await ben.online.sideboard()
    await until(online, 'update', () => online.update.match.game === 2)
    assert.equal(ann.part, '1 2')

    // Who comes with nothing gets the events of this game.
    await until(online, 'update', () => online.update.view.turn > 2)
    const late = new Online(`127.0.0.1:${port}`)
    await late.resume(ben.online.seat)
    await until(late, 'update', () => late.update)
    const { missed, events, seen } = late.update
    assert(missed === 0 && events.length < seen && events.length >= ben.events.length)
    late.close()
    await ben.online.comeBack()
    for (const p of [ann, ben]) p.beside = () => p.online.sideboard().catch(() => {})
    await Promise.all([ann.over(), ben.over()])
    const { wins, results, result } = online.update.match
    assert(wins[result.won] === 2 && results.length >= 2)
    for (const p of [ann, ben]) assert.deepEqual(p.events, (await wholeStory(p)).events)
    assert((await ben.online.comeBack(), await ben.online.record()).setup.best_of === 3)
    for (const p of [ann, ben]) p.online.close()
  })

  await step('lost connections and a server that stops', async () => {
    const [ann, ben] = [new Player('Ann', { at: port + 1, every: 5 }), new Player('Ben', { every: 5 })]
    const { online } = ann
    await online.create('Ann', small)
    await ben.online.join(online.seat.room, 'Ben')
    await Promise.all([ann.getReady(), ben.getReady()])
    await online.request('start')
    const states = []
    online.on('status', s => states.push(s.state))
    for (let i = 1; i <= 3; i++) {
      const turn = online.update?.view.turn ?? 0
      await until(online, 'update', () => online.update?.view.turn > turn)
      cut()
      await until(online, 'status', () => online.status.state === 'waiting')
      await until(online, 'status', () => online.status.state === 'open')
      await ann.decide()
    }
    assert.deepEqual(states.slice(0, 3), ['waiting', 'connecting', 'open'])

    await until(online, 'update', () => online.update.view.turn > 6)
    ann.paused = ben.paused = true
    await stopServer()
    await until(online, 'status', () => online.status.state === 'waiting')
    assert(states.length >= 9)
    await startServer()
    ann.paused = ben.paused = false
    await Promise.all([ann, ben].map(p => until(p.online, 'status', () => p.online.connected)))
    assert.equal(online.room.phase, 'playing')
    await Promise.all([ann.decide(), ben.decide()])
    await Promise.all([ann.over(), ben.over()])
    for (const p of [ann, ben]) assert.deepEqual(p.events, (await wholeStory(p)).events)
    for (const p of [ann, ben]) p.online.close()
  })

  // The 3D table does this. Here the program that started the server crashes, and nobody is left to read what it says.
  await step('a server that another program starts', async () => {
    const at = port + 100
    const folder = await mkdtemp(join(tmpdir(), 'online-test-'))
    const start = async () => {
      const started = spawn(program, ['--listen', `127.0.0.1:${at}`, '--data', folder, '--requests', '5000', '--stop-with-stdin'])
      process.on('exit', () => started.kill('SIGKILL'))
      for await (const text of started.stdout.iterator({ destroyOnReturn: false })) if (`${text}`.includes(`Listening on 127.0.0.1:${at}`)) break
      return started
    }
    const ends = started => new Promise((resolve, reject) => {
      started.once('exit', resolve)
      setTimeout(reject, 20000, new Error('the server did not stop')).unref()
      for (const pipe of [started.stdin, started.stdout, started.stderr]) pipe.destroy()
    })
    const first = await start()
    const [ann, ben] = [new Player('Ann', { at, every: 5 }), new Player('Ben', { at, every: 5 })]
    const { online } = ann
    await online.create('Ann', small)
    await ben.online.join(online.seat.room, 'Ben')
    await Promise.all([ann.getReady(), ben.getReady()])
    await online.request('start')
    await until(online, 'update', () => online.update?.view.turn > 4)
    ann.paused = ben.paused = true
    await wait(200)
    assert.equal(await ends(first), 0)
    await until(online, 'status', () => online.status.state === 'waiting')
    const second = await start()
    // `goOn` notices if anything of the game is lost.
    await Promise.all([ann, ben].map(p => until(p.online, 'status', () => p.online.connected)))
    ann.paused = ben.paused = false
    await Promise.all([ann.decide(), ben.decide()])
    await Promise.all([ann.over(), ben.over()])
    for (const p of [ann, ben]) p.online.close()
    assert.equal(await ends(second), 0)
    await rm(folder, { recursive: true, force: true, maxRetries: 5 })
  })

  await step('a program that tells who speaks', async () => {
    const online = new Online(`127.0.0.1:${port}`)
    await online.create('Ann', small)
    const old = await online.voiceKey()
    const key = await online.voiceKey()
    assert(key && key !== old)
    const levels = []
    online.on('voice', m => levels.push(m))
    const program = new Online(`127.0.0.1:${port}`)
    const { room } = online.seat
    await assert.rejects(program.attach(room, old))
    await program.attach(room, key)
    await until(program, 'room', () => program.room?.seats[0].name === 'Ann')
    await program.request('voice', { seat: 0, level: 0.5 })
    await until(online, 'voice', () => levels.length)
    // That is our own seat.
    assert.deepEqual(levels, [{ seat: 0, level: 0.5 }])
    program.close()
    online.close()
  })

  await step('what is refused', async () => {
    const online = new Online(`127.0.0.1:${port}`)
    await assert.rejects(online.join('AAAAAA', 'Ann'), { code: 'no_room' })
    // The connection is still good for a better code.
    await online.create('Ann', { ...small, format: 'commander' })
    await assert.rejects(online.request('deck', { list: '4 Forest\n1 Nonsense' }), e => e.code === 'deck' && e.problems.some(p => p.message.includes('Nonsense')))
    await assert.rejects(online.request('jump'), { code: 'bad_request' })

    const storage = memory()
    storage.setItem('online-seat', JSON.stringify({ ...online.seat, token: 'wrong' }))
    const thief = new Online(`127.0.0.1:${port}`, { storage })
    await assert.rejects(thief.resume(rememberedSeat(storage)), { code: 'token' })
    assert.equal(thief.status.state, 'closed')
    assert.equal(rememberedSeat(storage), null)

    const guest = new Online(`127.0.0.1:${port}`)
    await guest.join(online.seat.room, 'Ben')
    await online.request('free', { seat: 1 })
    await until(guest, 'status', () => guest.status.state === 'closed')
    assert.equal(guest.status.why.code, 'removed')
    assert.equal(guest.seat, null)
    online.close()

    const nobody = new Online('127.0.0.1:1', { waits: [10, 10] })
    await assert.rejects(nobody.resume({ address: 'x', room: 'AAAAAA', token: 'x' }), { code: 'connection' })
    await until(nobody, 'status', () => nobody.status.state === 'closed')
    assert(nobody.seat)
  })
} finally {
  proxy.close()
  cut()
  if (serverRuns()) await stopServer()
  await rm(data, { recursive: true, force: true })
}
