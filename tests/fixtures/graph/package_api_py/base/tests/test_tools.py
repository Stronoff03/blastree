from pkg.tools import slugify


class TestTools:
    def test_slugify(self):
        assert slugify("A") == "a"

    def test_shout_removed_later(self):
        assert True
