class NormalizeStage:
    def apply(self, text: str) -> str:
        return text.strip().lower()


class PrefixStage:
    def apply(self, text: str) -> str:
        return f"stage:{text}"


def normalize_input(stage: NormalizeStage, text: str) -> str:
    return stage.apply(text)


def prefix_input(stage: PrefixStage, text: str) -> str:
    return stage.apply(text)
