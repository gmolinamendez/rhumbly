<?php
namespace App\Models;
use Illuminate\Database\Eloquent\{Model as Base, Attributes\Scope as QueryScope};
use Domain\Post as Entry;

class Account extends Base {
    protected $table = 'accounts';
    protected $fillable = ['email'];
    protected function casts(): array { return ['post' => Entry::class]; }
    public function posts() { return $this->hasMany(Entry::class); }
    #[QueryScope]
    protected function active($query) {}
}

class Legacy extends InternalModel {}
