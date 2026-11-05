"""Registry of available drivers. To add a new kind of light, create a Driver subclass
in this package and register it here."""
from .artnet import ArtNetDriver
from .base import Driver
from .ddp import DDPDriver
from .e131 import E131Driver
from .govee import GoveeDriver

DRIVERS = {cls.id: cls for cls in (GoveeDriver, DDPDriver, E131Driver, ArtNetDriver)}


def get_driver(driver_id):
    try:
        return DRIVERS[driver_id]
    except KeyError:
        raise ValueError(f"unknown driver '{driver_id}' (available: {', '.join(DRIVERS)})")


__all__ = ["DRIVERS", "Driver", "get_driver"]
