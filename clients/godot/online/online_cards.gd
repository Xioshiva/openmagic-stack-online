class_name OnlineCards
extends RefCounted
## The server's definitions of its cards, by the numbers that its messages use. In a game over the network it stands in for
## the table's CardBook: the engine on the own computer may be another version, and count its cards in another way.

## How many the server tells at once.
const AT_ONCE := 200
## The highest bits of a number say which face is up. The last 64 numbers come from the rules: first three for face-down
## cards, then emblems, the monarch and the like. The view has their names and texts, so nobody asks the server.
const FRONT := 0xfffffff
const BUILT_IN := FRONT - 63
## The events that hold the number of a card.
const TELLING := ["moved", "token_created", "spell_cast"]

var _known := {}
## Cards in the last view, if nothing was missing there: {id: what the message said}. Most of them come again.
var _complete := {}


## The same as CardBook.definition. 0 is the card itself, 1 the first of its `faces`.
func definition(number: int) -> Dictionary:
	var at := number & FRONT
	var card: Dictionary = _known.get(at, {})
	if card.is_empty():
		return {"name": "", "types": ["creature"], "power": 2, "toughness": 2, "text": "Face down."} if at >= BUILT_IN and at < BUILT_IN + 3 \
			else {"name": "", "types": [], "text": ""}
	var faces: Variant = card.get("faces")
	var side := number >> 28
	return faces[side - 1] if side > 0 and faces is Array and side <= faces.size() and faces[side - 1] is Dictionary else card


func is_known(number: int) -> bool:
	return number & FRONT >= BUILT_IN or _known.has(number & FRONT)


## Takes the `cards` of a message: definitions by number, as text.
func learn(cards: Dictionary) -> void:
	for number: Variant in cards:
		if str(number).is_valid_int() and cards[number] is Dictionary:
			_known[str(number).to_int() & FRONT] = cards[number]


## Another server counts in another way.
func forget() -> void:
	_known.clear()
	_complete.clear()


## The cards in what a player sees that are not known yet, those that events tell of, and those that somebody shows
## after a game.
func missing(view: Dictionary, events: Array = [], after: Array = []) -> Array[int]:
	var found := {}
	var complete := {}
	_look_through(view, found, complete)
	_complete = complete
	for one: Dictionary in after:
		for number: Variant in one.get("hand", []) + one.get("next", []):
			_note(number, found)
	for one: Variant in events:
		var about := OnlineMessage.part(one, "event") if one is Dictionary else {}
		# In others, "card" is the id of an object.
		if about.get("type") in TELLING:
			_note(about.get("card"), found)
	var out: Array[int] = []
	out.assign(found.keys())
	return out


func _look_through(value: Variant, found: Dictionary, complete: Dictionary) -> void:
	if value is Array:
		for one: Variant in value:
			if one is Dictionary or one is Array:
				_look_through(one, found, complete)
	elif value is Dictionary:
		var id: Variant = value.get("id") if value.has("now") else null
		if id != null and is_same(_complete.get(id), value):
			complete[id] = value
			return
		_note(value.get("card"), found)
		# What lies under a permanent are numbers only.
		for number: Variant in value.get("under") if value.get("under") is Array else []:
			_note(number, found)
		for key: Variant in value:
			# What a card is at the moment holds no numbers of other cards, and is the largest part of it.
			if key != "now" and (value[key] is Dictionary or value[key] is Array):
				_look_through(value[key], found, complete)
		if id != null and found.is_empty():
			complete[id] = value


func _note(number: Variant, found: Dictionary) -> void:
	if number is int and number >= 0 and not is_known(number):
		found[number & FRONT] = true
