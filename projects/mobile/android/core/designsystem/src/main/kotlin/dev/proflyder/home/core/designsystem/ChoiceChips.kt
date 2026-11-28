package dev.proflyder.home.core.designsystem

import android.view.LayoutInflater
import com.google.android.material.chip.Chip
import com.google.android.material.chip.ChipGroup

data class Choice(val id: String, val label: String, val selected: Boolean)

fun ChipGroup.bindChoices(choices: List<Choice>, onSelect: (String) -> Unit) {
    while (childCount > choices.size) removeViewAt(childCount - 1)
    while (childCount < choices.size) addView(choiceChip())
    choices.forEachIndexed { index, choice -> (getChildAt(index) as Chip).bindChoice(choice, onSelect) }
}

private fun ChipGroup.choiceChip(): Chip =
    LayoutInflater.from(context).inflate(R.layout.ds_choice_chip, this, false) as Chip

private fun Chip.bindChoice(choice: Choice, onSelect: (String) -> Unit) {
    text = choice.label
    isChecked = choice.selected
    setOnClickListener { reselect(choice, onSelect) }
}

private fun Chip.reselect(choice: Choice, onSelect: (String) -> Unit) {
    isChecked = choice.selected
    if (!choice.selected) onSelect(choice.id)
}
