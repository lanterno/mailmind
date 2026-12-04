"""What the API tests ask of the fictional world and its fake servers, beyond what the world itself answers."""


def server_boxes(world, name):
    """Where the corpus message `name` is on the fake server: [(account, folder)], sorted."""
    return sorted((s[0], s[1]) for s in world.where(name)["server"])
