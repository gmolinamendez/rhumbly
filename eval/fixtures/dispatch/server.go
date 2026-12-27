package dispatch

type HealthServer struct{}

func (s *HealthServer) Respond() string {
	return "ok"
}

type StatusServer struct{}

func (s *StatusServer) Respond() string {
	return "ready"
}

func respondHealth(server *HealthServer) string {
	return server.Respond()
}

func respondStatus(server *StatusServer) string {
	return server.Respond()
}
