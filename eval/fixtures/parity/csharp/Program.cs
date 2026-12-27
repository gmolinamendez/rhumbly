using System.Text;

interface IWorker
{
    int Run();
}

sealed class LocalWorker : IWorker
{
    public int Run() => 7;
}

static class Parity
{
    public static int parity_leaf() => 1;

    public static int parity_entry(IWorker worker)
    {
        int direct = parity_leaf();
        return direct + worker.Run();
    }
}
