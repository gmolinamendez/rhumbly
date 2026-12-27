<?php
use Illuminate\Support\Facades\{Route as Router, View as Views};

Router::view('/form', 'components.forms.input');
Views::make('components.forms.input', ['value' => $value]);
view($dynamicView);
