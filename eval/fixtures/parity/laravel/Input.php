<?php
namespace App\View\Components\Forms;
use Illuminate\View\Component as Base;

class Input extends Base {
    public function render() { return view('components.forms.input', compact('label')); }
}
