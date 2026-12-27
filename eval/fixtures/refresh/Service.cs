using Primary = Eval.Refresh.Repository<string>;

namespace Eval.Refresh;

public class Service
{
    public string Reload(Primary repository, string value)
    {
        return repository.Refresh(value);
    }

    public string RefreshCache(Cache cache, string value)
    {
        return cache.Refresh(value);
    }
}
