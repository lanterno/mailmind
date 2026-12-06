"""The time zones MailMind's image knows (deploy/Dockerfile), on the install (conftest.py says where it runs): a zone's
older name, which Chrome and other V8 browsers send as a person's time zone, has its zone file as the current name does,
so the server keeps it (POST /api/preferences `time_zone`) rather than leave the person on the server's own zone.
"""
import pytest

# Each older name V8 gives, beside the name it is now.
OLDER_NAMES = [
    ("Asia/Calcutta", "Asia/Kolkata"),
    ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
    ("Asia/Katmandu", "Asia/Kathmandu"),
    ("Asia/Rangoon", "Asia/Yangon"),
    ("Europe/Kiev", "Europe/Kyiv"),
    ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
    ("America/Godthab", "America/Nuuk"),
]


@pytest.mark.install
@pytest.mark.parametrize("older, current", OLDER_NAMES)
def test_the_image_has_a_zone_s_older_name_as_well_as_its_current_one(install, older, current):
    for name in (current, older):
        found = install.compose("exec", "-T", "mailmind", "test", "-e", f"/usr/share/zoneinfo/{name}", check=False)
        assert found.returncode == 0, f"MailMind's image has no zone file named {name}"
