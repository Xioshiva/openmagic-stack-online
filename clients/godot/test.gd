extends SceneTree
## Tests the client library against a real server, without a picture:
## godot --headless --path . --script res://test.gd -- PATH_TO_SERVER [FOLDER WITH COMMANDER DECKS]
## Before that, once: ./get_table.sh and godot --headless --path . --import


func _init() -> void:
	_run.call_deferred()


func _run() -> void:
	if not FileAccess.file_exists("res://table/game/table_game.gd"):
		printerr("FAILED: OnlineGame needs the table's TableGame. Run ./get_table.sh and then godot --headless --path . --import")
		return quit(1)
	var failed := 0
	for part: String in ["parts", "games"]:
		var script: GDScript = load("res://test/%s.gd" % part)
		if not script or not script.can_instantiate():
			printerr("FAILED: test/%s.gd cannot be used. Was the project imported?" % part)
			return quit(1)
		var test: Node = script.new()
		root.add_child(test)
		await test.run(OS.get_cmdline_user_args())
		failed += test.failed
		print("%s: %d checks, %d failed" % [part, test.checked, test.failed])
		test.queue_free()
		await process_frame
	quit(1 if failed else 0)
