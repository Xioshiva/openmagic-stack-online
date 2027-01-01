class_name TableLayout
extends RefCounted
## Stands in for the table's own class in the tests: the only thing that the table's words need from it.


static func side_of(card: Dictionary) -> int:
	var protector: Variant = card.get("protector")
	return protector if protector != null else card.now.controller
