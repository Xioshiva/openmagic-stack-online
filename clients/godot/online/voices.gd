class_name Voices
extends Node
## Gives every seat a mouth that follows the voice of its player.

## Somebody begins or stops to speak. For a sign beside their name.
signal speaking_changed(seat: int, on: bool)

## The characters by seat. Each needs a property `spoken`, a Vector3 with how much its mouth shows aa, oh and ee, from 0 to
## 1. It is set at every frame.
var people: Array = []

var _mouths: Array[Mouth] = []
var _spoke: Array[bool] = []


## Listens to everybody, and to the player's own microphone if there is one. Another program in the room, such as a bot
## in a voice chat, can measure the player's own voice as well. Then it comes from the server.
func follow(client: OnlineClient, own: Microphone = null) -> void:
	client.voiced.connect(func(seat: int, level: float) -> void:
		if seat != client.seat or not own or not own.is_on:
			hear(seat, level))
	if own:
		own.level_changed.connect(func(level: float) -> void: hear(client.seat, level))


func hear(seat: int, level: float) -> void:
	if seat < 0 or seat >= people.size():
		return
	while _mouths.size() <= seat:
		_mouths.append(Mouth.new())
		_spoke.append(false)
	_mouths[seat].hear(level)


func is_speaking(seat: int) -> bool:
	return seat < _mouths.size() and _mouths[seat].is_talking()


func _process(delta: float) -> void:
	for seat in _mouths.size():
		var mouth := _mouths[seat]
		mouth.step(delta)
		if seat < people.size() and is_instance_valid(people[seat]):
			people[seat].spoken = mouth.shapes
		if mouth.is_talking() != _spoke[seat]:
			_spoke[seat] = not _spoke[seat]
			speaking_changed.emit(seat, _spoke[seat])


## Nobody keeps an open mouth when a game ends in the middle of a word.
func _exit_tree() -> void:
	for person: Variant in people:
		if is_instance_valid(person):
			person.spoken = Vector3.ZERO
