class_name OnlineMessage
extends RefCounted
## Reads what a server sends. Everything in it comes from a stranger, so nothing here trusts it.

## How long an unpacked message may be. The server never sends more than half of that.
const LONGEST := 32 * 1024 * 1024
## How deep lists may lie in lists.
const DEEPEST := 60
const EXACT := 9007199254740992.0


## The message of one frame of the connection, or nothing if it is none. Long ones come packed with gzip. `reader` is a
## MessageReader of the table's library, because Godot itself needs several pictures for the update of a full table. Without
## one it is read here, with the same result.
static func read(bytes: PackedByteArray, is_text: bool, reader: RefCounted = null) -> Dictionary:
	var plain := bytes if is_text else bytes.decompress_dynamic(LONGEST, FileAccess.COMPRESSION_GZIP)
	var out: Variant = reader.read(plain) if reader else _parsed(plain.get_string_from_utf8())
	if not out is Dictionary or not out.get("type") is String:
		return {}
	if out.type == "record":
		# It is for the engine, and has numbers that Godot would round.
		return {"type": "record", "record": _inside(plain.get_string_from_utf8(), "record")}
	return out if reader else whole(out)


static func _parsed(text: String) -> Variant:
	var json := JSON.new()
	return json.data if json.parse(text) == OK else null


## Makes the whole numbers in lists and dictionaries whole again, and returns the value itself. JSON makes every number a
## float, but the table compares and looks things up with ints, as the engine on the own computer gives them.
static func whole(value: Variant, depth := 0) -> Variant:
	match typeof(value):
		TYPE_FLOAT:
			return int(value) if value == floorf(value) and absf(value) < EXACT else value
		TYPE_ARRAY:
			for i: int in value.size():
				var one: Variant = value[i]
				if typeof(one) >= TYPE_DICTIONARY or typeof(one) == TYPE_FLOAT:
					value[i] = whole(one, depth + 1) if depth < DEEPEST else null
		TYPE_DICTIONARY:
			for key: Variant in value:
				var one: Variant = value[key]
				if typeof(one) >= TYPE_DICTIONARY or typeof(one) == TYPE_FLOAT:
					value[key] = whole(one, depth + 1) if depth < DEEPEST else null
	return value


## The text of the field with this name, if it is a dictionary and the last field.
static func _inside(text: String, field: String) -> String:
	var at := text.find("\"%s\":{" % field)
	var out := text.substr(at + field.length() + 3).strip_edges().trim_suffix("}") if at >= 0 else ""
	return out if JSON.new().parse(out) == OK else ""


# ---- Fields that may be missing or something else ----

static func number(from: Dictionary, field: String, otherwise := 0) -> int:
	var found: Variant = from.get(field)
	return found if found is int else otherwise


static func words(from: Dictionary, field: String, otherwise := "") -> String:
	var found: Variant = from.get(field)
	return found if found is String else otherwise


static func is_on(from: Dictionary, field: String) -> bool:
	var found: Variant = from.get(field)
	return found is bool and found


static func list(from: Dictionary, field: String) -> Array:
	var found: Variant = from.get(field)
	return found if found is Array else []


static func part(from: Dictionary, field: String) -> Dictionary:
	var found: Variant = from.get(field)
	return found if found is Dictionary else {}


## The room with every field that docs/PROTOCOL.md names, whatever came.
static func room_of(from: Dictionary) -> Dictionary:
	var seats := list(from, "seats").map(func(one: Variant) -> Dictionary: return _seat_of(one if one is Dictionary else {}))
	var wanted := part(from, "options")
	var phase := words(from, "phase", "lobby")
	return {
		"room": words(from, "room"), "phase": phase if phase in ["lobby", "playing", "over"] else "lobby", "game": number(from, "game"),
		"host": number(from, "host", -1), "you": number(from, "you", -1), "seats": seats,
		"options": {
			"format": words(wanted, "format", "commander"), "seats": clampi(number(wanted, "seats", seats.size()), 2, 6), "best_of": maxi(number(wanted, "best_of", 1), 1), "pace_ms": number(wanted, "pace_ms", 400),
			"clock": wanted.get("clock") if wanted.get("clock") is Dictionary else null, "locked": is_on(wanted, "locked"),
		},
	}


static func _seat_of(from: Dictionary) -> Dictionary:
	var kind := words(from, "kind")
	if kind not in ["player", "bot"]:
		return {"kind": "free"}
	var deck := part(from, "deck")
	var out := from.duplicate()
	out.merge({"name": words(from, "name", "?"), "figure": words(from, "figure"), "deck": {"name": words(deck, "name"), "cards": number(deck, "cards")} if deck else null}, true)
	if kind == "bot":
		out.bot = words(from, "bot", "bot")
	else:
		out.merge({"connected": is_on(from, "connected"), "ready": is_on(from, "ready"), "left": is_on(from, "left"), "stand_in": from.get("stand_in") if from.get("stand_in") is String else null}, true)
	return out


## Whether this is an update that a game can go on with. What the engine says about the cards is not looked at.
static func is_update(from: Dictionary) -> bool:
	var view := part(from, "view")
	var names := list(from, "names")
	var count := names.size()
	if not ["game", "revision", "seen", "seat"].all(func(field: String) -> bool: return number(from, field, -1) >= 0) \
			or not count or not names.all(func(one: Variant) -> bool: return one is String) or from.seat >= count:
		return false
	if not (view.get("turn") is int and view.get("step") is String and view.get("active") is int and view.has("result")) \
			or list(view, "players").size() != count \
			or not ["hand", "battlefield", "exile", "stack", "combat", "looking_at"].all(func(field: String) -> bool: return view.get(field) is Array):
		return false
	from.can_take_back = is_on(from, "can_take_back")
	from["match"] = _match_of(part(from, "match"), count)
	from.after = list(from, "after").filter(_is_shown)
	if from.after.size() != count:
		from.after = []
	from.merge({"decision": null})
	if not from.get("events") is Array or not from.events.all(_is_event.bind(count)):
		return false
	return from.decision == null or _is_decision(from.decision)


## How a fight would end, as TableGame.outcome has it, whatever came.
static func outcome_of(from: Dictionary) -> Dictionary:
	var is_number := func(one: Variant) -> bool: return one is int
	var out := {"type": "fight_foreseen", "id": from.get("id"), "unsure": is_on(from, "unsure"), "players": []}
	for field: String in ["gone", "may_go", "at_risk"]:
		out[field] = list(from, field).filter(is_number)
	for one: Variant in list(from, "players"):
		if one is Dictionary and ["player", "damage", "life", "poison"].all(func(field: String) -> bool: return one.get(field) is int):
			out.players.append({"player": one.player, "damage": one.damage, "life": one.life, "poison": one.poison, "lost": is_on(one, "lost")})
	return out


## Where a match stands, or null for a single game. `next` is only there between two games.
static func _match_of(from: Dictionary, players: int) -> Variant:
	var wins := list(from, "wins")
	if number(from, "game") < 1 or wins.size() != players or not wins.all(func(one: Variant) -> bool: return one is int):
		return null
	var next: Variant = null
	var told := part(from, "next")
	var ready := list(told, "ready")
	if ready.size() == players:
		next = {"ready": ready.map(func(one: Variant) -> bool: return one is bool and one), "chooser": clampi(number(told, "chooser"), 0, players - 1),
			"deck": _lists_of(part(told, "deck")), "original": _lists_of(part(told, "original")),
			"free_cards": list(told, "free_cards").filter(func(one: Variant) -> bool: return one is String)}
	return {"best_of": number(from, "best_of", 1), "game": from.game, "wins": wins, "results": list(from, "results"),
		"result": from.get("result") if from.get("result") is Dictionary else null, "next": next}


## The two parts of a deck that can change between two games, as lists of [name, number].
static func _lists_of(from: Dictionary) -> Dictionary:
	var is_card := func(one: Variant) -> bool: return one is Array and one.size() == 2 and one[0] is String and one[1] is int and one[1] > 0
	return {"main": list(from, "main").filter(is_card), "sideboard": list(from, "sideboard").filter(is_card)}


## Whether this tells what a seat shows after the game: {left, shown}, and `hand` and `next` as far as this player may know.
static func _is_shown(one: Variant) -> bool:
	return one is Dictionary and one.get("left") is int and one.get("shown") is bool \
		and ["hand", "next"].all(func(field: String) -> bool: return not one.has(field) or one[field] is Array and one[field].all(func(n: Variant) -> bool: return n is int)) \
		and (not one.shown or one.has("hand") and one.has("next"))


static func _is_event(line: Variant, players: int) -> bool:
	if not line is Dictionary or not part(line, "event").get("type") is String or not (line.get("text") == null or line.text is String):
		return false
	line.merge({"text": null})
	var who: Variant = line.event.get("player")
	return who == null or who is int and who >= 0 and who < players


static func _is_decision(from: Variant) -> bool:
	return from is Dictionary and from.has("kind") and from.get("question") is String and list(from, "options").size() > 0 \
		and from.options.all(func(one: Variant) -> bool: return one is Dictionary and one.get("index") is int and one.get("text") is String and one.has("choice"))
