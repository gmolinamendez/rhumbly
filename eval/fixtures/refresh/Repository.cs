namespace Eval.Refresh;

public class Repository<T>
{
    public T Refresh(T value)
    {
        return value;
    }

    public T Refresh(T value, int retries)
    {
        return Refresh(value);
    }
}

public class Cache
{
    public string Refresh(string value)
    {
        return value.Trim();
    }
}
